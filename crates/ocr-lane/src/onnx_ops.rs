//! Low-level ONNX Runtime session builders and tensor runners.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbImage;
use ort::environment::Environment;
use ort::ep::CPU;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::assign::LineQuad;
use crate::crop::{
    LAYOUT_INPUT_SIZE, REC_INPUT_HEIGHT, crop_line_quad, crop_size, pack_rec_batch,
    prepare_det_tensor, prepare_layout_tensor,
};
use crate::ctc::{CtcDecoder, REC_BATCH_SIZE};
use crate::dbnet::{DbConfig, extract_line_quads};
use crate::engine::RecognizeError;
use crate::language::{ProbeSample, RecLineOutput};
use crate::layout::RawLayoutBox;
use crate::types::ImageSize;

/// Paired recognition outputs from running both Korean and CJK recognizers on probe crops.
pub(crate) struct DualProbeBatch {
    pub(crate) ko: Vec<RecLineOutput>,
    pub(crate) cjk: Vec<RecLineOutput>,
    pub(crate) samples: Vec<ProbeSample>,
}

/// Runs both recognizers on the lines `quads` of `image` and pairs their outputs.
pub(crate) fn run_dual_probe(
    rec_ko: &mut Session,
    dec_ko: &CtcDecoder,
    rec_cjk: &mut Session,
    dec_cjk: &CtcDecoder,
    image: &RgbImage,
    quads: &[LineQuad],
    cancelled: &AtomicBool,
) -> Result<DualProbeBatch, RecognizeError> {
    let ko = run_rec_lines(rec_ko, dec_ko, image, quads, cancelled)?;
    let cjk = run_rec_lines(rec_cjk, dec_cjk, image, quads, cancelled)?;
    let samples = ko
        .iter()
        .cloned()
        .zip(cjk.iter().cloned())
        .map(|(ko_out, cjk_out)| ProbeSample {
            ko: ko_out,
            cjk: cjk_out,
        })
        .collect();
    Ok(DualProbeBatch { ko, cjk, samples })
}

/// Builds a CPU-only ONNX Runtime session with memory arena disabled (bounding peak RSS).
pub(crate) fn build_session(
    env: &Environment,
    model_path: &Path,
    threads: usize,
) -> anyhow::Result<Session> {
    let mut builder = Session::builder(env)
        .map_err(|error| anyhow::anyhow!("creating session builder: {error}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|error| anyhow::anyhow!("setting optimization level: {error}"))?
        .with_intra_threads(threads)
        .map_err(|error| anyhow::anyhow!("setting intra threads: {error}"))?
        .with_inter_threads(1)
        .map_err(|error| anyhow::anyhow!("setting inter threads: {error}"))?
        .with_intra_op_spinning(false)
        .map_err(|error| anyhow::anyhow!("disabling intra-op spinning: {error}"))?
        .with_inter_op_spinning(false)
        .map_err(|error| anyhow::anyhow!("disabling inter-op spinning: {error}"))?
        .with_execution_providers([CPU::default().with_arena_allocator(false).build()])
        .map_err(|error| anyhow::anyhow!("configuring CPU provider: {error}"))?;
    builder
        .commit_from_file(model_path)
        .map_err(|error| anyhow::anyhow!("loading ONNX model {}: {error}", model_path.display()))
}

/// Checks a model's first output as it declares it: a tensor of `rank` axes, with the
/// sizes in `fixed` (axis, size) wherever the model fixes them. An axis the model leaves
/// dynamic is checked on each run.
pub(crate) fn check_declared_output(
    session: &Session,
    model_path: &Path,
    rank: usize,
    fixed: &[(usize, usize)],
) -> anyhow::Result<()> {
    let model = model_path.display();
    let outlet = session
        .outputs()
        .first()
        .ok_or_else(|| anyhow::anyhow!("model {model} declares no output"))?;
    let shape = outlet.dtype().tensor_shape().ok_or_else(|| {
        anyhow::anyhow!("model {model}: output {} is not a tensor", outlet.name())
    })?;
    if shape.len() != rank {
        anyhow::bail!(
            "model {model}: output {} has {} axes, not {rank}",
            outlet.name(),
            shape.len()
        );
    }
    for &(axis, size) in fixed {
        let declared = shape[axis];
        if usize::try_from(declared).is_ok_and(|declared| declared != size) {
            anyhow::bail!(
                "model {model}: output {} axis {axis} is {declared}, not {size}",
                outlet.name()
            );
        }
    }
    Ok(())
}

/// The sizes of an output's axes, each positive, with as many values as they make.
fn output_dims(
    what: &str,
    shape: &[i64],
    rank: usize,
    len: usize,
) -> Result<Vec<usize>, RecognizeError> {
    let wrong = || {
        RecognizeError::Inference(format!(
            "unexpected {what} output: shape {shape:?}, {len} values"
        ))
    };
    if shape.len() != rank {
        return Err(wrong());
    }
    let dims: Vec<usize> = shape
        .iter()
        .map(|&size| usize::try_from(size).ok().filter(|&size| size > 0))
        .collect::<Option<_>>()
        .ok_or_else(wrong)?;
    let product = dims
        .iter()
        .try_fold(1_usize, |product, &size| product.checked_mul(size));
    if product != Some(len) {
        return Err(wrong());
    }
    Ok(dims)
}

/// The time steps of a recognizer's `[batch, steps, vocab]` logits, which must hold one
/// line per crop sent and the decoder's whole vocabulary.
pub(crate) fn rec_output_steps(
    shape: &[i64],
    len: usize,
    batch: usize,
    vocab: usize,
) -> Result<usize, RecognizeError> {
    let dims = output_dims("rec", shape, 3, len)?;
    if dims[0] != batch || dims[2] != vocab {
        return Err(RecognizeError::Inference(format!(
            "rec output {shape:?} for {batch} lines and a vocabulary of {vocab}"
        )));
    }
    Ok(dims[1])
}

/// The height and width of the detector's `[1, 1, H, W]` probability map.
pub(crate) fn det_output_size(shape: &[i64], len: usize) -> Result<(usize, usize), RecognizeError> {
    let dims = output_dims("det", shape, 4, len)?;
    if dims[0] != 1 || dims[1] != 1 {
        return Err(RecognizeError::Inference(format!(
            "det output {shape:?} is not one probability map"
        )));
    }
    Ok((dims[2], dims[3]))
}

/// Reads the embedded `"character"` dictionary metadata from a PaddleOCR/RapidOCR ONNX model.
pub(crate) fn read_decoder(session: &Session, model_path: &Path) -> anyhow::Result<CtcDecoder> {
    let meta = session.metadata().map_err(|error| {
        anyhow::anyhow!("reading metadata of {}: {error}", model_path.display())
    })?;
    let chars = meta.custom("character").ok_or_else(|| {
        anyhow::anyhow!(
            "model {} lacks embedded 'character' metadata",
            model_path.display()
        )
    })?;
    Ok(CtcDecoder::from_metadata(&chars))
}

/// Runs `PP-DocLayoutV3_onnx` on `image` and returns raw `[N, 7]` detections.
pub(crate) fn run_layout(
    session: &mut Session,
    image: &RgbImage,
) -> Result<Vec<RawLayoutBox>, RecognizeError> {
    let input_data = prepare_layout_tensor(image);
    let side = usize::try_from(LAYOUT_INPUT_SIZE).expect("800 fits in usize");
    let side_f = u32_to_f32(LAYOUT_INPUT_SIZE);
    let scale_y = side_f / u32_to_f32(image.height().max(1));
    let scale_x = side_f / u32_to_f32(image.width().max(1));

    let im_shape = Tensor::from_array(([1_usize, 2], vec![side_f, side_f]))
        .map_err(|error| RecognizeError::Inference(format!("layout im_shape tensor: {error}")))?;
    let image_tensor = Tensor::from_array(([1_usize, 3, side, side], input_data))
        .map_err(|error| RecognizeError::Inference(format!("layout image tensor: {error}")))?;
    let scale_factor = Tensor::from_array(([1_usize, 2], vec![scale_y, scale_x]))
        .map_err(|error| RecognizeError::Inference(format!("layout scale tensor: {error}")))?;

    let outputs = session
        .run(ort::inputs![
            "im_shape" => im_shape,
            "image" => image_tensor,
            "scale_factor" => scale_factor
        ])
        .map_err(|error| RecognizeError::Inference(format!("layout session run: {error}")))?;

    let (shape, values) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|error| RecognizeError::Inference(format!("extracting layout boxes: {error}")))?;

    let (rows, remainder) = values.as_chunks::<7>();
    let declared_rows = usize::try_from(shape[0]).ok();
    if shape.len() != 2
        || shape[1] != 7
        || !remainder.is_empty()
        || declared_rows != Some(rows.len())
    {
        return Err(RecognizeError::Inference(format!(
            "unexpected layout output: shape {shape:?}, {} values",
            values.len()
        )));
    }
    let mut boxes = Vec::with_capacity(rows.len());
    for row in rows {
        boxes.push(RawLayoutBox {
            class_id: f32_to_usize(row[0]),
            score: row[1],
            x1: row[2],
            y1: row[3],
            x2: row[4],
            y2: row[5],
            reading_order: row[6],
        });
    }
    Ok(boxes)
}

/// Runs whole-page `DBNet` detection and extracts sorted text-line quadrilaterals.
pub(crate) fn run_det(
    session: &mut Session,
    image: &RgbImage,
    max_side: u32,
) -> Result<Vec<LineQuad>, RecognizeError> {
    let (data, dst_w, dst_h) = prepare_det_tensor(image, max_side);
    let w_usize = usize::try_from(dst_w).expect("det width fits in usize");
    let h_usize = usize::try_from(dst_h).expect("det height fits in usize");
    let input = Tensor::from_array(([1_usize, 3, h_usize, w_usize], data))
        .map_err(|error| RecognizeError::Inference(format!("det tensor: {error}")))?;
    let outputs = session
        .run(ort::inputs!["x" => input])
        .map_err(|error| RecognizeError::Inference(format!("det session run: {error}")))?;
    let (shape, prob_map) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|error| RecognizeError::Inference(format!("extracting det map: {error}")))?;
    let (map_h, map_w) = det_output_size(shape, prob_map.len())?;
    let original = ImageSize {
        width: image.width(),
        height: image.height(),
    };
    Ok(extract_line_quads(
        prob_map,
        map_w,
        map_h,
        original,
        DbConfig::default(),
    ))
}

/// Recognizes the lines `quads` of `image` in batches of similar aspect, cropping each
/// batch only when it is read, so no more than one batch of crops is alive at a time.
pub(crate) fn run_rec_lines(
    session: &mut Session,
    ctc: &CtcDecoder,
    image: &RgbImage,
    quads: &[LineQuad],
    cancelled: &AtomicBool,
) -> Result<Vec<RecLineOutput>, RecognizeError> {
    if quads.is_empty() {
        return Ok(Vec::new());
    }
    let aspects: Vec<f32> = quads
        .iter()
        .map(|&quad| {
            let (width, height) = crop_size(quad);
            u32_to_f32(width) / u32_to_f32(height.max(1))
        })
        .collect();
    let mut order: Vec<usize> = (0..quads.len()).collect();
    order.sort_by(|&a, &b| aspects[a].total_cmp(&aspects[b]));

    let rec_h = usize::try_from(REC_INPUT_HEIGHT).expect("48 fits in usize");
    let mut results: Vec<Option<RecLineOutput>> = vec![None; quads.len()];

    for chunk in order.chunks(REC_BATCH_SIZE) {
        if cancelled.load(Ordering::Relaxed) {
            return Err(RecognizeError::Cancelled);
        }
        let crops: Vec<RgbImage> = chunk
            .iter()
            .map(|&idx| crop_line_quad(image, quads[idx]))
            .collect();
        let batch_imgs: Vec<&RgbImage> = crops.iter().collect();
        let (data, batch_w) = pack_rec_batch(&batch_imgs);
        let input = Tensor::from_array(([chunk.len(), 3, rec_h, batch_w], data))
            .map_err(|error| RecognizeError::Inference(format!("rec tensor: {error}")))?;
        let outputs = session
            .run(ort::inputs!["x" => input])
            .map_err(|error| RecognizeError::Inference(format!("rec session run: {error}")))?;
        let (shape, logits) = outputs[0].try_extract_tensor::<f32>().map_err(|error| {
            RecognizeError::Inference(format!("extracting rec logits: {error}"))
        })?;
        let vocab = ctc.vocab_size();
        let steps = rec_output_steps(shape, logits.len(), chunk.len(), vocab)?;
        let batch_lines = ctc.decode_batch(logits, chunk.len(), steps, vocab);
        for (&orig_idx, item) in chunk.iter().zip(batch_lines) {
            results[orig_idx] = Some(item);
        }
    }

    Ok(results
        .into_iter()
        .map(|item| {
            item.unwrap_or(RecLineOutput {
                text: String::new(),
                mean_conf: 0.0,
                char_confs: Vec::new(),
            })
        })
        .collect())
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "image dimensions (< 12_000) convert cleanly to f32"
)]
const fn u32_to_f32(value: u32) -> f32 {
    value as f32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative class id in 0..25 fits in usize"
)]
fn f32_to_usize(value: f32) -> usize {
    value.max(0.0).round() as usize
}

#[cfg(test)]
mod tests {
    use super::{det_output_size, rec_output_steps};

    #[test]
    fn a_recognizer_output_must_hold_every_line_and_the_whole_vocabulary() {
        assert_eq!(
            rec_output_steps(&[6, 40, 100], 6 * 40 * 100, 6, 100).ok(),
            Some(40)
        );
        for (shape, len, why) in [
            (vec![1, 40, 100], 40 * 100, "one line for a batch of six"),
            (vec![6, 40, 120], 6 * 40 * 120, "a larger vocabulary"),
            (vec![6, 40, 90], 6 * 40 * 90, "a smaller vocabulary"),
            (vec![6, 0, 100], 0, "no time steps"),
            (
                vec![6, 40, 100],
                6 * 40 * 100 - 1,
                "fewer values than the shape",
            ),
            (vec![6, 40], 6 * 40, "two axes"),
        ] {
            assert!(rec_output_steps(&shape, len, 6, 100).is_err(), "{why}");
        }
    }

    #[test]
    fn a_detector_output_must_be_one_map_of_its_size() {
        assert_eq!(
            det_output_size(&[1, 1, 64, 32], 64 * 32).ok(),
            Some((64, 32))
        );
        for (shape, len, why) in [
            (vec![1, 2, 64, 32], 2 * 64 * 32, "two planes"),
            (vec![2, 1, 64, 32], 2 * 64 * 32, "two images"),
            (
                vec![1, 1, 64, 32],
                64 * 32 - 1,
                "fewer values than the shape",
            ),
            (vec![1, 1, -1, 32], 0, "a dynamic size left at run time"),
        ] {
            assert!(det_output_size(&shape, len).is_err(), "{why}");
        }
    }
}
