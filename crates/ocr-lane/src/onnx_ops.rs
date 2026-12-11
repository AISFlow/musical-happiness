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
    LAYOUT_INPUT_SIZE, REC_INPUT_HEIGHT, pack_rec_batch, prepare_det_tensor, prepare_layout_tensor,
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

/// Runs both recognizers on the indexed line crops and pairs their outputs.
pub(crate) fn run_dual_probe(
    rec_ko: &mut Session,
    dec_ko: &CtcDecoder,
    rec_cjk: &mut Session,
    dec_cjk: &CtcDecoder,
    crops: &[Option<RgbImage>],
    indices: &[usize],
    cancelled: &AtomicBool,
) -> Result<DualProbeBatch, RecognizeError> {
    let imgs: Vec<&RgbImage> = indices
        .iter()
        .filter_map(|&idx| crops[idx].as_ref())
        .collect();
    let ko = run_rec_batch(rec_ko, dec_ko, &imgs, cancelled)?;
    let cjk = run_rec_batch(rec_cjk, dec_cjk, &imgs, cancelled)?;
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

    if shape.len() != 2 || shape[1] != 7 {
        return Err(RecognizeError::Inference(format!(
            "unexpected layout output shape: {shape:?}"
        )));
    }
    let count = usize::try_from(shape[0]).unwrap_or(0);
    let mut boxes = Vec::with_capacity(count);
    let (rows, _remainder) = values.as_chunks::<7>();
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
    if shape.len() != 4 {
        return Err(RecognizeError::Inference(format!(
            "unexpected det output shape: {shape:?}"
        )));
    }
    let map_h = usize::try_from(shape[2]).unwrap_or(0);
    let map_w = usize::try_from(shape[3]).unwrap_or(0);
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

/// Recognizes a slice of cropped text-line images in aspect-ratio-sorted batches.
pub(crate) fn run_rec_batch(
    session: &mut Session,
    ctc: &CtcDecoder,
    crops: &[&RgbImage],
    cancelled: &AtomicBool,
) -> Result<Vec<RecLineOutput>, RecognizeError> {
    if crops.is_empty() {
        return Ok(Vec::new());
    }
    let mut order: Vec<usize> = (0..crops.len()).collect();
    order.sort_by(|&a, &b| {
        let ra = u32_to_f32(crops[a].width()) / u32_to_f32(crops[a].height().max(1));
        let rb = u32_to_f32(crops[b].width()) / u32_to_f32(crops[b].height().max(1));
        ra.total_cmp(&rb)
    });

    let rec_h = usize::try_from(REC_INPUT_HEIGHT).expect("48 fits in usize");
    let mut results: Vec<Option<RecLineOutput>> = vec![None; crops.len()];

    for chunk in order.chunks(REC_BATCH_SIZE) {
        if cancelled.load(Ordering::Relaxed) {
            return Err(RecognizeError::Cancelled);
        }
        let batch_imgs: Vec<&RgbImage> = chunk.iter().map(|&idx| crops[idx]).collect();
        let (data, batch_w) = pack_rec_batch(&batch_imgs);
        let input = Tensor::from_array(([chunk.len(), 3, rec_h, batch_w], data))
            .map_err(|error| RecognizeError::Inference(format!("rec tensor: {error}")))?;
        let outputs = session
            .run(ort::inputs!["x" => input])
            .map_err(|error| RecognizeError::Inference(format!("rec session run: {error}")))?;
        let (shape, logits) = outputs[0].try_extract_tensor::<f32>().map_err(|error| {
            RecognizeError::Inference(format!("extracting rec logits: {error}"))
        })?;
        if shape.len() != 3 {
            return Err(RecognizeError::Inference(format!(
                "unexpected rec output shape: {shape:?}"
            )));
        }
        let batch = usize::try_from(shape[0]).unwrap_or(0);
        let steps = usize::try_from(shape[1]).unwrap_or(0);
        let vocab = usize::try_from(shape[2]).unwrap_or(0);
        let batch_lines = ctc.decode_batch(logits, batch, steps, vocab);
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
