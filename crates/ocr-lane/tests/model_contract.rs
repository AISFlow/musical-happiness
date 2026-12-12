//! The lane refuses, before it listens, a model that does not take what the lane feeds it
//! or does not give back what the lane reads.
//!
//! Each case swaps the layout model for a tiny one built here (a single `Constant` node)
//! and loads it with the pinned detector and recognizers, in a process of its own: ONNX
//! Runtime allows one environment per process. Needs `target/ocr-lane/` like
//! `model_accuracy`, so it is ignored in CI:
//! `cargo test -p fvoci-ocr-lane --test model_contract -- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fvoci_ocr_lane::engine::{EngineConfig, ModelPaths, OnnxEngine};

/// ONNX `TensorProto.DataType` codes.
const FLOAT: u64 = 1;
const DOUBLE: u64 = 11;

/// One protobuf field: its number and wire form.
enum Field<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(u8::try_from(value & 0x7f).expect("seven bits") | 0x80);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("under 0x80"));
}

/// Encodes a protobuf message from its fields, in order.
fn message(fields: &[(u64, Field<'_>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (number, field) in fields {
        match field {
            Field::Varint(value) => {
                push_varint(&mut out, number << 3);
                push_varint(&mut out, *value);
            }
            Field::Bytes(bytes) => {
                push_varint(&mut out, (number << 3) | 2);
                push_varint(&mut out, u64::try_from(bytes.len()).expect("small"));
                out.extend_from_slice(bytes);
            }
        }
    }
    out
}

/// An ONNX dimension: a size, or a symbol for one the model leaves open.
enum Dim {
    Size(u64),
    Open(&'static str),
}

/// A `ValueInfoProto` for a tensor named `name` of `element` with `dims`.
fn tensor_info(name: &str, element: u64, dims: &[Dim]) -> Vec<u8> {
    let dims: Vec<Vec<u8>> = dims
        .iter()
        .map(|dim| match dim {
            Dim::Size(size) => message(&[(1, Field::Varint(*size))]),
            Dim::Open(symbol) => message(&[(2, Field::Bytes(symbol.as_bytes()))]),
        })
        .collect();
    let shape_fields: Vec<(u64, Field<'_>)> =
        dims.iter().map(|dim| (1, Field::Bytes(dim))).collect();
    let shape = message(&shape_fields);
    let tensor = message(&[(1, Field::Varint(element)), (2, Field::Bytes(&shape))]);
    let value_type = message(&[(1, Field::Bytes(&tensor))]);
    message(&[
        (1, Field::Bytes(name.as_bytes())),
        (2, Field::Bytes(&value_type)),
    ])
}

/// A layout model with these inputs, all float32, whose one output is a constant `[1, 7]`
/// of `output_element`, declared `[N, 7]`.
fn layout_model(input_names: &[&str], output_element: u64) -> Vec<u8> {
    let raw: Vec<u8> = if output_element == DOUBLE {
        (0..7).flat_map(|_| 0.0_f64.to_le_bytes()).collect()
    } else {
        (0..7).flat_map(|_| 0.0_f32.to_le_bytes()).collect()
    };
    let value = message(&[
        (1, Field::Varint(1)),
        (1, Field::Varint(7)),
        (2, Field::Varint(output_element)),
        (9, Field::Bytes(&raw)),
    ]);
    let attribute = message(&[
        (1, Field::Bytes(b"value")),
        (5, Field::Bytes(&value)),
        (20, Field::Varint(4)),
    ]);
    let node = message(&[
        (2, Field::Bytes(b"boxes")),
        (4, Field::Bytes(b"Constant")),
        (5, Field::Bytes(&attribute)),
    ]);
    let inputs: Vec<Vec<u8>> = input_names
        .iter()
        .map(|&name| {
            let dims: &[Dim] = if name == "im_shape" || name == "scale_factor" {
                &[Dim::Open("batch"), Dim::Size(2)]
            } else {
                &[
                    Dim::Open("batch"),
                    Dim::Size(3),
                    Dim::Size(800),
                    Dim::Size(800),
                ]
            };
            tensor_info(name, FLOAT, dims)
        })
        .collect();
    let output = tensor_info("boxes", output_element, &[Dim::Open("boxes"), Dim::Size(7)]);
    let mut graph_fields = vec![(1, Field::Bytes(&node)), (2, Field::Bytes(b"layout"))];
    graph_fields.extend(inputs.iter().map(|input| (11, Field::Bytes(input))));
    graph_fields.push((12, Field::Bytes(&output)));
    let graph = message(&graph_fields);
    let opset = message(&[(1, Field::Bytes(b"")), (2, Field::Varint(13))]);
    message(&[
        (1, Field::Varint(8)),
        (7, Field::Bytes(&graph)),
        (8, Field::Bytes(&opset)),
    ])
}

fn lane_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target/ocr-lane")
}

/// Loads the pinned models with the layout model `bytes` in place of the pinned one.
fn load_with_layout(name: &str, bytes: &[u8]) -> anyhow::Result<OnnxEngine> {
    let root = lane_root();
    let dir = root.join("contract-models");
    fs::create_dir_all(&dir).expect("model directory");
    let layout = dir.join(format!("{name}.onnx"));
    fs::write(&layout, bytes).expect("model written");
    let models = ModelPaths {
        layout,
        ..ModelPaths::in_dir(root.join("models/canonical"))
    };
    let config = EngineConfig {
        intra_threads: 1,
        ..EngineConfig::default()
    };
    OnnxEngine::load(root.join("ort/libonnxruntime.so"), &models, config)
}

/// Selects the case a child process loads.
const CASE_VAR: &str = "OCR_LANE_CONTRACT_CASE";
const TEST_NAME: &str = "a_model_the_lane_cannot_feed_or_read_is_refused_before_ready";
/// Starts the line a child prints with how its load ended.
const OUTCOME: &str = "contract-case-outcome: ";

fn case_model(case: &str) -> Vec<u8> {
    match case {
        "control" => layout_model(&["im_shape", "image", "scale_factor"], FLOAT),
        "renamed-input" => layout_model(&["im_shape", "pixels", "scale_factor"], FLOAT),
        "double-output" => layout_model(&["im_shape", "image", "scale_factor"], DOUBLE),
        other => panic!("unknown case {other}"),
    }
}

/// Loads `case` in a new process of this test binary and returns how the load ended.
fn load_in_child(case: &str) -> String {
    let output = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", TEST_NAME, "--ignored", "--nocapture"])
        .env(CASE_VAR, case)
        .output()
        .expect("child runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .find_map(|line| line.strip_prefix(OUTCOME))
        .unwrap_or_else(|| panic!("{case}: no outcome; stdout: {stdout}"))
        .to_owned()
}

#[test]
#[ignore = "needs ONNX Runtime and the models under target/ocr-lane/"]
fn a_model_the_lane_cannot_feed_or_read_is_refused_before_ready() {
    if let Ok(case) = std::env::var(CASE_VAR) {
        let outcome = match load_with_layout(&case, &case_model(&case)) {
            Ok(_) => "loaded".to_owned(),
            Err(error) => format!("refused: {error:#}"),
        };
        println!("{OUTCOME}{outcome}");
        return;
    }
    // The control, built the same way, is what the lane feeds and reads: it loads.
    assert_eq!(
        load_in_child("control"),
        "loaded",
        "the control model loads"
    );
    for (case, named) in [
        ("renamed-input", ["pixels", "image"]),
        ("double-output", ["boxes", "Float64"]),
    ] {
        let outcome = load_in_child(case);
        let error = outcome
            .strip_prefix("refused: ")
            .unwrap_or_else(|| panic!("{case}: the lane loaded a layout model it cannot use"));
        assert!(
            error.contains(&format!("{case}.onnx")),
            "{case}: the error names the model: {error}"
        );
        for word in named {
            assert!(
                error.contains(word),
                "{case}: the error names {word}: {error}"
            );
        }
    }
}
