//! The engine called directly, without the HTTP checks in front of it. Needs the models
//! under `target/ocr-lane/`, so it is ignored in CI:
//! `cargo test -p fvoci-ocr-lane --test engine_edges -- --ignored`.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use image::{Rgb, RgbImage};

use fvoci_ocr_lane::engine::{
    EngineConfig, ModelPaths, OnnxEngine, PageRecognizer as _, RecognizeError,
};

#[test]
#[ignore = "needs ONNX Runtime and the models under target/ocr-lane/"]
fn an_empty_page_is_refused_and_the_engine_reads_the_next() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ocr-lane");
    let config = EngineConfig {
        intra_threads: 2,
        ..EngineConfig::default()
    };
    let engine = OnnxEngine::load(
        root.join("ort/libonnxruntime.so"),
        &ModelPaths::in_dir(root.join("models/canonical")),
        config,
    )
    .expect("the pinned models load");
    let not_cancelled = AtomicBool::new(false);

    for (width, height) in [(0, 1), (1, 0), (0, 0)] {
        let outcome = engine.recognize_page(&RgbImage::new(width, height), None, &not_cancelled);
        assert!(
            matches!(outcome, Err(RecognizeError::Inference(_))),
            "{width} x {height} is refused: {outcome:?}"
        );
    }
    let page = RgbImage::from_pixel(200, 100, Rgb([255, 255, 255]));
    let outcome = engine.recognize_page(&page, None, &not_cancelled);
    assert!(outcome.is_ok(), "the next page is read: {outcome:?}");

    let cancelled = AtomicBool::new(true);
    let outcome = engine.recognize_page(&page, None, &cancelled);
    assert!(
        matches!(outcome, Err(RecognizeError::Cancelled)),
        "a cancelled page is not read: {outcome:?}"
    );
}
