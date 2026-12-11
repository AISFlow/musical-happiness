//! What the lane feeds each model and reads back, checked against what the model declares
//! before the lane reports ready: a model it cannot use fails at startup, naming the model
//! and the tensor, instead of failing every page with a 500.

use std::collections::BTreeSet;
use std::path::Path;

use ort::session::Session;
use ort::value::{Outlet, TensorElementType};

use crate::crop::{LAYOUT_INPUT_SIZE, REC_INPUT_HEIGHT};

/// The layout model's three inputs, by name.
pub(crate) const LAYOUT_IM_SHAPE: &str = "im_shape";
pub(crate) const LAYOUT_IMAGE: &str = "image";
pub(crate) const LAYOUT_SCALE_FACTOR: &str = "scale_factor";
/// The one input of the detector and of each recognizer.
pub(crate) const LINE_MODEL_INPUT: &str = "x";

/// What the lane needs of one axis of a tensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    /// Always this size: the model may fix it or leave it open.
    Is(usize),
    /// A size the lane changes from run to run: the model must leave it open.
    Varies,
    /// A size the model decides, which the lane reads from each run.
    Any,
}

/// A float32 tensor the lane feeds: its name and axes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InputContract {
    name: &'static str,
    axes: Vec<Axis>,
}

/// The inputs a model must take, all of them and no others, and the axes of the first
/// output, which the lane reads as float32.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelContract {
    inputs: Vec<InputContract>,
    output: Vec<Axis>,
}

/// A tensor as a model declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declared {
    pub(crate) name: String,
    /// The element type, or `None` when the value is not a tensor.
    pub(crate) element: Option<TensorElementType>,
    /// The size of each axis, negative where the model leaves it open.
    pub(crate) shape: Vec<i64>,
}

/// `PP-DocLayoutV3`: the page at 800 × 800 with its size and scale; boxes of 7 values.
pub(crate) fn layout_contract() -> ModelContract {
    let side = usize::try_from(LAYOUT_INPUT_SIZE).expect("800 fits in usize");
    ModelContract {
        inputs: vec![
            input(LAYOUT_IM_SHAPE, vec![Axis::Is(1), Axis::Is(2)]),
            input(
                LAYOUT_IMAGE,
                vec![Axis::Is(1), Axis::Is(3), Axis::Is(side), Axis::Is(side)],
            ),
            input(LAYOUT_SCALE_FACTOR, vec![Axis::Is(1), Axis::Is(2)]),
        ],
        output: vec![Axis::Any, Axis::Is(7)],
    }
}

/// `DBNet`: one page of any size in, one probability map out.
pub(crate) fn det_contract() -> ModelContract {
    ModelContract {
        inputs: vec![input(
            LINE_MODEL_INPUT,
            vec![Axis::Is(1), Axis::Is(3), Axis::Varies, Axis::Varies],
        )],
        output: vec![Axis::Is(1), Axis::Is(1), Axis::Any, Axis::Any],
    }
}

/// A CTC recognizer: a batch of line crops 48 pixels high in, a score for each of the
/// `vocab` symbols at each time step out.
pub(crate) fn rec_contract(vocab: usize) -> ModelContract {
    let height = usize::try_from(REC_INPUT_HEIGHT).expect("48 fits in usize");
    ModelContract {
        inputs: vec![input(
            LINE_MODEL_INPUT,
            vec![Axis::Varies, Axis::Is(3), Axis::Is(height), Axis::Varies],
        )],
        output: vec![Axis::Varies, Axis::Any, Axis::Is(vocab)],
    }
}

fn input(name: &'static str, axes: Vec<Axis>) -> InputContract {
    InputContract { name, axes }
}

/// Checks the model at `model_path`, loaded as `session`, against `contract`.
///
/// # Errors
///
/// Names the model and the first input or output that breaks the contract.
pub(crate) fn check_model(
    session: &Session,
    model_path: &Path,
    contract: &ModelContract,
) -> anyhow::Result<()> {
    let inputs: Vec<Declared> = session.inputs().iter().map(declared).collect();
    let outputs: Vec<Declared> = session.outputs().iter().map(declared).collect();
    check_declared(contract, &inputs, &outputs)
        .map_err(|problem| anyhow::anyhow!("model {}: {problem}", model_path.display()))
}

fn declared(outlet: &Outlet) -> Declared {
    let dtype = outlet.dtype();
    Declared {
        name: outlet.name().to_owned(),
        element: dtype.tensor_type(),
        shape: dtype.tensor_shape().map_or_default(|shape| shape.to_vec()),
    }
}

/// What in `inputs` and `outputs`, as a model declares them, breaks `contract`.
pub(crate) fn check_declared(
    contract: &ModelContract,
    inputs: &[Declared],
    outputs: &[Declared],
) -> Result<(), String> {
    let declared_names: BTreeSet<&str> = inputs.iter().map(|tensor| tensor.name.as_str()).collect();
    for wanted in &contract.inputs {
        let tensor = inputs
            .iter()
            .find(|tensor| tensor.name == wanted.name)
            .ok_or_else(|| {
                format!(
                    "lacks input {}, which the lane feeds (it declares {declared_names:?})",
                    wanted.name
                )
            })?;
        check_tensor(&format!("input {}", wanted.name), tensor, &wanted.axes)?;
    }
    if let Some(extra) = inputs.iter().find(|tensor| {
        contract
            .inputs
            .iter()
            .all(|wanted| wanted.name != tensor.name)
    }) {
        return Err(format!(
            "declares input {}, which the lane does not feed",
            extra.name
        ));
    }
    let output = outputs.first().ok_or("declares no output")?;
    check_tensor(&format!("output {}", output.name), output, &contract.output)
}

fn check_tensor(what: &str, tensor: &Declared, axes: &[Axis]) -> Result<(), String> {
    match tensor.element {
        Some(TensorElementType::Float32) => {}
        Some(element) => return Err(format!("{what} is {element:?}, not Float32")),
        None => return Err(format!("{what} is not a tensor")),
    }
    if tensor.shape.len() != axes.len() {
        return Err(format!(
            "{what} has {} axes, not {}",
            tensor.shape.len(),
            axes.len()
        ));
    }
    for (index, (&size, &axis)) in tensor.shape.iter().zip(axes).enumerate() {
        let Ok(fixed) = usize::try_from(size) else {
            continue; // left open
        };
        match axis {
            Axis::Is(wanted) if fixed == wanted => {}
            Axis::Is(wanted) => {
                return Err(format!("{what} axis {index} is {fixed}, not {wanted}"));
            }
            Axis::Varies => {
                return Err(format!(
                    "{what} axis {index} is fixed at {fixed}, but the lane varies it"
                ));
            }
            Axis::Any => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ort::value::TensorElementType::{Float16, Float32, Float64, Int32};

    use super::{Declared, check_declared, det_contract, layout_contract, rec_contract};

    fn tensor(name: &str, element: ort::value::TensorElementType, shape: &[i64]) -> Declared {
        Declared {
            name: name.to_owned(),
            element: Some(element),
            shape: shape.to_vec(),
        }
    }

    /// The pinned `PP-DocLayoutV3` as ONNX Runtime 1.31 reads it.
    fn pinned_layout() -> (Vec<Declared>, Vec<Declared>) {
        (
            vec![
                tensor("im_shape", Float32, &[-1, 2]),
                tensor("image", Float32, &[-1, 3, 800, 800]),
                tensor("scale_factor", Float32, &[-1, 2]),
            ],
            vec![
                tensor("fetch_name_0", Float32, &[-1, 7]),
                tensor("fetch_name_1", Int32, &[-1]),
                tensor("fetch_name_2", Int32, &[-1, 200, 200]),
            ],
        )
    }

    #[test]
    fn the_pinned_models_meet_their_contracts() {
        let (inputs, outputs) = pinned_layout();
        assert_eq!(
            check_declared(&layout_contract(), &inputs, &outputs),
            Ok(())
        );
        let det_in = [tensor("x", Float32, &[-1, 3, -1, -1])];
        let det_out = [tensor("fetch_name_0", Float32, &[-1, 1, -1, -1])];
        assert_eq!(check_declared(&det_contract(), &det_in, &det_out), Ok(()));
        let ko_in = [tensor("x", Float32, &[-1, 3, -1, -1])];
        let ko_out = [tensor("fetch_name_0", Float32, &[-1, -1, 11947])];
        assert_eq!(
            check_declared(&rec_contract(11947), &ko_in, &ko_out),
            Ok(())
        );
        let cjk_in = [tensor("x", Float32, &[-1, 3, 48, -1])];
        let cjk_out = [tensor("fetch_name_0", Float32, &[-1, -1, 18710])];
        assert_eq!(
            check_declared(&rec_contract(18710), &cjk_in, &cjk_out),
            Ok(())
        );
    }

    /// Breaks a model's declared inputs or outputs.
    type Break = fn(&mut Vec<Declared>, &mut Vec<Declared>);

    #[test]
    fn a_layout_model_the_lane_cannot_feed_or_read_is_named() {
        let cases: [(&str, Break, &str); 8] = [
            (
                "an input renamed",
                |inputs, _| inputs[1].name = "pixels".to_owned(),
                "lacks input image",
            ),
            (
                "an input the lane does not feed",
                |inputs, _| inputs.push(tensor("mask", Float32, &[-1, 1])),
                "declares input mask",
            ),
            (
                "a float16 input",
                |inputs, _| inputs[1].element = Some(Float16),
                "input image is Float16",
            ),
            (
                "an input of another size",
                |inputs, _| inputs[1].shape = vec![-1, 3, 640, 640],
                "input image axis 2 is 640, not 800",
            ),
            (
                "an input of another rank",
                |inputs, _| inputs[0].shape = vec![2],
                "input im_shape has 1 axes, not 2",
            ),
            (
                "a float64 output",
                |_, outputs| outputs[0].element = Some(Float64),
                "output fetch_name_0 is Float64",
            ),
            (
                "an output that is not a tensor",
                |_, outputs| outputs[0].element = None,
                "output fetch_name_0 is not a tensor",
            ),
            (
                "boxes of six values",
                |_, outputs| outputs[0].shape = vec![-1, 6],
                "output fetch_name_0 axis 1 is 6, not 7",
            ),
        ];
        for (why, break_it, named) in cases {
            let (mut inputs, mut outputs) = pinned_layout();
            break_it(&mut inputs, &mut outputs);
            let problem = check_declared(&layout_contract(), &inputs, &outputs).expect_err(why);
            assert!(problem.contains(named), "{why}: {problem}");
        }
        let (inputs, mut outputs) = pinned_layout();
        outputs[0].shape = vec![300, 7];
        assert_eq!(
            check_declared(&layout_contract(), &inputs, &outputs),
            Ok(()),
            "a fixed number of boxes is the model's to choose"
        );
        assert_eq!(
            check_declared(&layout_contract(), &inputs, &[]),
            Err("declares no output".to_owned())
        );
    }

    #[test]
    fn an_axis_the_lane_varies_must_be_left_open() {
        let fixed_page = [tensor("x", Float32, &[1, 3, 640, 640])];
        let det_out = [tensor("y", Float32, &[-1, 1, -1, -1])];
        let problem = check_declared(&det_contract(), &fixed_page, &det_out).expect_err("fixed");
        assert!(
            problem.contains("input x axis 2 is fixed at 640"),
            "{problem}"
        );

        let rec_in = [tensor("x", Float32, &[-1, 3, 48, -1])];
        let fixed_batch = [tensor("x", Float32, &[6, 3, 48, -1])];
        let rec_out = [tensor("y", Float32, &[-1, -1, 100])];
        let problem =
            check_declared(&rec_contract(100), &fixed_batch, &rec_out).expect_err("batch");
        assert!(problem.contains("axis 0 is fixed at 6"), "{problem}");
        let short = [tensor("x", Float32, &[-1, 3, 32, -1])];
        let problem = check_declared(&rec_contract(100), &short, &rec_out).expect_err("height");
        assert!(problem.contains("axis 2 is 32, not 48"), "{problem}");
        let fixed_steps = [tensor("y", Float32, &[-1, 40, 100])];
        assert_eq!(
            check_declared(&rec_contract(100), &rec_in, &fixed_steps),
            Ok(())
        );
        let problem = check_declared(&rec_contract(120), &rec_in, &rec_out).expect_err("vocab");
        assert!(problem.contains("axis 2 is 100, not 120"), "{problem}");
    }
}
