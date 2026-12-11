//! OCR engine trait and ONNX Runtime implementation (`PP-DocLayoutV3` + `PP-OCRv5` / `PP-OCRv6`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use image::RgbImage;
use ort::environment::Environment;
use ort::session::Session;

use crate::assign::{
    HanjaFlag, LineQuad, RecognizedLine, assemble_regions, assign_lines_to_regions,
    split_cross_column_lines,
};
use crate::crop::{DET_MAX_SIDE_LEN, crop_line_quad};
use crate::ctc::{CtcDecoder, DEFAULT_TEXT_SCORE};
use crate::hanja::{HanjaSignals, compute_hanja_signals, should_flag_hanja};
use crate::language::{
    FALLBACK_PROBE_LINES, MAX_PROBE_LINES, ProbeDecision, ProbeSample, RecLineOutput,
    RecognizerFamily, decide_from_probes, finalize_language, has_native_script_evidence,
    select_fallback_probe_indices, select_probe_indices,
};
use crate::layout::{
    LAYOUT_NMS_IOU_THRESHOLD, LAYOUT_SCORE_THRESHOLD, LayoutRegion, PageOrientation,
    page_orientation, postprocess_layout,
};
use crate::onnx_ops::{
    DualProbeBatch, build_session, read_decoder, run_det, run_dual_probe, run_layout, run_rec_batch,
};
use crate::types::{ImageSize, Language, Need, PageResponse, TimingsMs};

/// Failure returned by a [`PageRecognizer`].
#[derive(Debug, thiserror::Error)]
pub enum RecognizeError {
    /// Recognition stopped because the per-page timeout expired.
    #[error("page recognition timed out")]
    Cancelled,
    /// Underlying ONNX Runtime or model error.
    #[error("ocr inference failed: {0}")]
    Inference(String),
}

/// Abstract page OCR engine (implemented by [`OnnxEngine`] and test fakes).
pub trait PageRecognizer: Send + Sync {
    /// Recognizes a decoded RGB page image, respecting `cancelled` between stages.
    ///
    /// # Errors
    ///
    /// Returns [`RecognizeError::Cancelled`] on timeout or [`RecognizeError::Inference`] on
    /// runtime failure.
    fn recognize_page(
        &self,
        image: &RgbImage,
        hint: Option<Language>,
        cancelled: &AtomicBool,
    ) -> Result<PageResponse, RecognizeError>;
}

/// Filesystem paths to the four ONNX models required by Tier 1.
#[derive(Debug, Clone)]
pub struct ModelPaths {
    /// `PP-DocLayoutV3_onnx` layout model (`inference.onnx`).
    pub layout: PathBuf,
    /// `DBNet` text-line detector (`PP-OCRv6_det_small.onnx` or `ch_PP-OCRv5_det_mobile.onnx`).
    pub det: PathBuf,
    /// `PP-OCRv5` Korean mobile recognizer (`korean_PP-OCRv5_rec_mobile.onnx`).
    pub rec_ko: PathBuf,
    /// `PP-OCRv6` small multilingual recognizer (`PP-OCRv6_rec_small.onnx`).
    pub rec_cjk: PathBuf,
}

impl ModelPaths {
    /// Resolves the canonical filenames inside `models_dir`.
    pub fn in_dir(models_dir: impl AsRef<Path>) -> Self {
        let root = models_dir.as_ref();
        Self {
            layout: root.join("pp-doclayoutv3.onnx"),
            det: root.join("det.onnx"),
            rec_ko: root.join("rec-ko.onnx"),
            rec_cjk: root.join("rec-cjk.onnx"),
        }
    }
}

/// Tuning knobs for [`OnnxEngine`].
#[derive(Debug, Clone, Copy)]
pub struct EngineConfig {
    /// Number of intra-op CPU threads per ONNX Runtime session (default 3 for Ampere A1).
    pub intra_threads: usize,
    /// Maximum side length fed into whole-page `DBNet` detection.
    pub det_max_side: u32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            intra_threads: 3,
            det_max_side: DET_MAX_SIDE_LEN,
        }
    }
}

/// Detailed diagnostics returned alongside [`PageResponse`] for offline corpus auditing.
#[derive(Debug, Clone)]
pub struct DetailedPageResult {
    /// Standard HTTP API page response.
    pub response: PageResponse,
    /// Korean+Hanja signals computed when the page was recognized as Korean.
    pub hanja_signals: Option<HanjaSignals>,
}

struct ModelSessions {
    _env: Environment,
    layout: Session,
    det: Session,
    rec_ko: Session,
    rec_cjk: Session,
    dec_ko: CtcDecoder,
    dec_cjk: CtcDecoder,
}

/// ONNX Runtime Tier 1 OCR engine holding all four sessions in memory.
pub struct OnnxEngine {
    sessions: Mutex<ModelSessions>,
    config: EngineConfig,
}

impl std::fmt::Debug for OnnxEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OnnxEngine")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl OnnxEngine {
    /// Dynamically loads `libonnxruntime` from `ort_lib_path` and initializes all four models.
    ///
    /// # Errors
    ///
    /// Returns an error if the shared library cannot be loaded, a model file is missing or
    /// invalid, or a recognizer model lacks embedded `"character"` metadata.
    pub fn load(
        ort_lib_path: impl AsRef<Path>,
        models: &ModelPaths,
        config: EngineConfig,
    ) -> anyhow::Result<Self> {
        let ort_path = ort_lib_path.as_ref();
        let env = ort::init_from(ort_path)
            .map_err(|error| anyhow::anyhow!("loading {}: {error}", ort_path.display()))?
            .with_name("fvoci-ocr-lane")
            .build()
            .map_err(|error| anyhow::anyhow!("initializing ORT environment: {error}"))?;

        let threads = config.intra_threads.max(1);
        let layout = build_session(&env, &models.layout, threads)?;
        let det = build_session(&env, &models.det, threads)?;
        let rec_ko = build_session(&env, &models.rec_ko, threads)?;
        let rec_cjk = build_session(&env, &models.rec_cjk, threads)?;

        let dec_ko = read_decoder(&rec_ko, &models.rec_ko)?;
        let dec_cjk = read_decoder(&rec_cjk, &models.rec_cjk)?;

        Ok(Self {
            sessions: Mutex::new(ModelSessions {
                _env: env,
                layout,
                det,
                rec_ko,
                rec_cjk,
                dec_ko,
                dec_cjk,
            }),
            config,
        })
    }

    /// Runs the full Tier 1 pipeline and also returns Korean+Hanja diagnostic signals.
    ///
    /// # Errors
    ///
    /// Returns [`RecognizeError::Cancelled`] or [`RecognizeError::Inference`].
    pub fn recognize_page_detailed(
        &self,
        image: &RgbImage,
        hint: Option<Language>,
        cancelled: &AtomicBool,
    ) -> Result<DetailedPageResult, RecognizeError> {
        let total_start = Instant::now();
        let size = ImageSize {
            width: image.width(),
            height: image.height(),
        };
        check_cancelled(cancelled)?;

        let mut guard = self.sessions.lock().map_err(|error| {
            RecognizeError::Inference(format!("session lock poisoned: {error}"))
        })?;
        let sessions = &mut *guard;

        // 1. Layout analysis via PP-DocLayoutV3.
        let t_layout = Instant::now();
        let raw_layout = run_layout(&mut sessions.layout, image)?;
        let layout_regions = postprocess_layout(
            &raw_layout,
            size,
            LAYOUT_SCORE_THRESHOLD,
            LAYOUT_NMS_IOU_THRESHOLD,
        );
        let orientation = page_orientation(&layout_regions);
        let layout_ms = elapsed_ms(t_layout);
        check_cancelled(cancelled)?;

        // 2. Whole-page DBNet detection + cross-column splitting + region assignment.
        let t_det = Instant::now();
        let raw_lines = run_det(&mut sessions.det, image, self.config.det_max_side)?;
        let lines = split_cross_column_lines(&raw_lines, &layout_regions);
        let assignments = assign_lines_to_regions(&lines, &layout_regions);
        let det_ms = elapsed_ms(t_det);
        check_cancelled(cancelled)?;

        // 3. Crop active (non-vertical, non-skipped-image) lines once.
        let crops: Vec<Option<RgbImage>> = lines
            .iter()
            .enumerate()
            .map(|(idx, &quad)| {
                is_readable_line(assignments[idx], &layout_regions)
                    .then(|| crop_line_quad(image, quad))
            })
            .collect();

        // 4. Dual-model probe + full recognition of remaining lines.
        let t_probe = Instant::now();
        let mut probe_run = probe_and_seed(
            sessions,
            &lines,
            &assignments,
            &layout_regions,
            &crops,
            hint,
            cancelled,
        )?;
        let probe_ms = elapsed_ms(t_probe);
        check_cancelled(cancelled)?;

        let t_rec = Instant::now();
        recognize_remaining(
            sessions,
            probe_run.decision.family,
            &crops,
            &mut probe_run.line_outputs,
            cancelled,
        )?;
        let rec_ms = elapsed_ms(t_rec);
        drop(guard);

        let timings = TimingsMs {
            decode: 0,
            layout: layout_ms,
            detect: det_ms,
            language_probe: probe_ms,
            recognize: rec_ms,
            tier2: 0,
            total: elapsed_ms(total_start),
        };
        Ok(build_detailed_result(
            size,
            &layout_regions,
            orientation,
            &lines,
            &assignments,
            &probe_run,
            hint,
            timings,
        ))
    }
}

impl PageRecognizer for OnnxEngine {
    fn recognize_page(
        &self,
        image: &RgbImage,
        hint: Option<Language>,
        cancelled: &AtomicBool,
    ) -> Result<PageResponse, RecognizeError> {
        self.recognize_page_detailed(image, hint, cancelled)
            .map(|detailed| detailed.response)
    }
}

struct ProbeRun {
    decision: ProbeDecision,
    samples: Vec<ProbeSample>,
    line_outputs: Vec<Option<RecLineOutput>>,
}

fn probe_and_seed(
    sessions: &mut ModelSessions,
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    layout_regions: &[LayoutRegion],
    crops: &[Option<RgbImage>],
    hint: Option<Language>,
    cancelled: &AtomicBool,
) -> Result<ProbeRun, RecognizeError> {
    let mut probe_indices: Vec<usize> =
        select_probe_indices(lines, assignments, layout_regions, MAX_PROBE_LINES)
            .into_iter()
            .filter(|&idx| crops[idx].is_some())
            .collect();
    let mut batch: DualProbeBatch = run_dual_probe(
        &mut sessions.rec_ko,
        &sessions.dec_ko,
        &mut sessions.rec_cjk,
        &sessions.dec_cjk,
        crops,
        &probe_indices,
        cancelled,
    )?;
    if !has_native_script_evidence(&batch.samples) {
        let extra: Vec<usize> = select_fallback_probe_indices(
            lines,
            assignments,
            layout_regions,
            &probe_indices,
            FALLBACK_PROBE_LINES,
        )
        .into_iter()
        .filter(|&idx| crops[idx].is_some())
        .collect();
        if !extra.is_empty() {
            let more = run_dual_probe(
                &mut sessions.rec_ko,
                &sessions.dec_ko,
                &mut sessions.rec_cjk,
                &sessions.dec_cjk,
                crops,
                &extra,
                cancelled,
            )?;
            probe_indices.extend(extra);
            batch.ko.extend(more.ko);
            batch.cjk.extend(more.cjk);
            batch.samples.extend(more.samples);
        }
    }
    let decision = decide_from_probes(&batch.samples, hint);
    let mut line_outputs: Vec<Option<RecLineOutput>> = vec![None; lines.len()];
    let chosen = match decision.family {
        RecognizerFamily::Korean => batch.ko,
        RecognizerFamily::CjkLatin => batch.cjk,
    };
    for (&idx, output) in probe_indices.iter().zip(chosen) {
        line_outputs[idx] = Some(output);
    }
    Ok(ProbeRun {
        decision,
        samples: batch.samples,
        line_outputs,
    })
}

fn recognize_remaining(
    sessions: &mut ModelSessions,
    family: RecognizerFamily,
    crops: &[Option<RgbImage>],
    line_outputs: &mut [Option<RecLineOutput>],
    cancelled: &AtomicBool,
) -> Result<(), RecognizeError> {
    let indices: Vec<usize> = crops
        .iter()
        .enumerate()
        .filter_map(|(idx, crop)| (crop.is_some() && line_outputs[idx].is_none()).then_some(idx))
        .collect();
    let imgs: Vec<&RgbImage> = indices
        .iter()
        .filter_map(|&idx| crops[idx].as_ref())
        .collect();
    let out = match family {
        RecognizerFamily::Korean => {
            run_rec_batch(&mut sessions.rec_ko, &sessions.dec_ko, &imgs, cancelled)?
        }
        RecognizerFamily::CjkLatin => {
            run_rec_batch(&mut sessions.rec_cjk, &sessions.dec_cjk, &imgs, cancelled)?
        }
    };
    for (idx, output) in indices.into_iter().zip(out) {
        line_outputs[idx] = Some(output);
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal assembly helper keeping recognize_page_detailed concise"
)]
fn build_detailed_result(
    size: ImageSize,
    layout_regions: &[LayoutRegion],
    orientation: PageOrientation,
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    probe_run: &ProbeRun,
    hint: Option<Language>,
    timings: TimingsMs,
) -> DetailedPageResult {
    let hanja_signals = (probe_run.decision.family == RecognizerFamily::Korean).then(|| {
        compute_hanja_signals(
            lines,
            assignments,
            layout_regions,
            &probe_run.line_outputs,
            &probe_run.samples,
        )
    });
    let hanja_flag = if hanja_signals.is_some_and(should_flag_hanja) {
        HanjaFlag::Flagged
    } else {
        HanjaFlag::None
    };

    let recognized: Vec<RecognizedLine> = lines
        .iter()
        .enumerate()
        .filter_map(|(idx, &quad)| {
            let output = probe_run.line_outputs[idx].as_ref()?;
            let trimmed = output.text.trim();
            if trimmed.is_empty() || output.mean_conf < DEFAULT_TEXT_SCORE {
                return None;
            }
            Some(RecognizedLine {
                quad,
                text: trimmed.to_owned(),
                confidence: output.mean_conf,
                region_index: assignments[idx],
            })
        })
        .collect();

    let (regions, page_text) = assemble_regions(
        layout_regions,
        &recognized,
        (size.width, size.height),
        hanja_flag,
    );
    let language = finalize_language(&probe_run.decision, &page_text, orientation, hint);

    let mut page_needs = Vec::new();
    if orientation == PageOrientation::MostlyVertical {
        page_needs.push(Need::Vertical);
    }
    if hanja_flag == HanjaFlag::Flagged && language.code == Language::Ko {
        page_needs.push(Need::Hanja);
    }

    DetailedPageResult {
        response: PageResponse {
            language,
            page_needs,
            image: size,
            regions,
            text: page_text,
            timings_ms: timings,
        },
        hanja_signals,
    }
}

fn is_readable_line(assignment: Option<usize>, regions: &[LayoutRegion]) -> bool {
    if regions.is_empty() {
        return true;
    }
    let Some(idx) = assignment else {
        return false;
    };
    regions
        .get(idx)
        .is_some_and(|reg| !reg.is_skipped_image() && !reg.is_vertical())
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), RecognizeError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(RecognizeError::Cancelled)
    } else {
        Ok(())
    }
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}
