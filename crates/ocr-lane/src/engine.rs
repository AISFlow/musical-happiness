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
use crate::language::{ProbeSample, RecognizerFamily, finalize_language};
use crate::layout::{
    LAYOUT_NMS_IOU_THRESHOLD, LAYOUT_SCORE_THRESHOLD, LayoutRegion, PageOrientation,
    page_orientation, postprocess_layout,
};
use crate::onnx_ops::{build_session, check_declared_output, read_decoder, run_det, run_layout};
use crate::probe::{ProbeRun, probe_and_seed, recognize_remaining};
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

/// How [`OnnxEngine`] chooses a page's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageChoice {
    /// The lane decides from the page; a hint, when given, is only a prior.
    Detect(Option<Language>),
    /// The given language is used as is: the oracle that offline evaluation measures
    /// detection against. The HTTP API never forces a language.
    Forced(Language),
}

/// Detailed diagnostics returned alongside [`PageResponse`] for offline corpus auditing.
#[derive(Debug, Clone)]
pub struct DetailedPageResult {
    /// Standard HTTP API page response.
    pub response: PageResponse,
    /// Korean+Hanja signals computed when the page was recognized as Korean.
    pub hanja_signals: Option<HanjaSignals>,
    /// Both recognizers' outputs on the probe lines, as the language choice read them.
    pub probe_samples: Vec<ProbeSample>,
}

/// The four ONNX Runtime sessions and the two recognizers' dictionaries, used one page at a time.
pub(crate) struct ModelSessions {
    _env: Environment,
    layout: Session,
    det: Session,
    pub(crate) rec_ko: Session,
    pub(crate) rec_cjk: Session,
    pub(crate) dec_ko: CtcDecoder,
    pub(crate) dec_cjk: CtcDecoder,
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
        check_declared_output(&layout, &models.layout, 2, &[(1, 7)])?;
        check_declared_output(&det, &models.det, 4, &[(0, 1), (1, 1)])?;
        check_declared_output(&rec_ko, &models.rec_ko, 3, &[(2, dec_ko.vocab_size())])?;
        check_declared_output(&rec_cjk, &models.rec_cjk, 3, &[(2, dec_cjk.vocab_size())])?;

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
        choice: LanguageChoice,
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
            choice,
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
            probe_run,
            choice,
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
        self.recognize_page_detailed(image, LanguageChoice::Detect(hint), cancelled)
            .map(|detailed| detailed.response)
    }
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
    probe_run: ProbeRun,
    choice: LanguageChoice,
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

    let (mut regions, page_text) = assemble_regions(
        layout_regions,
        &recognized,
        (size.width, size.height),
        hanja_flag,
    );
    let language = match choice {
        LanguageChoice::Detect(hint) => {
            finalize_language(&probe_run.decision, &page_text, orientation, hint)
        }
        LanguageChoice::Forced(_) => probe_run.decision.guess.clone(),
    };

    let mut page_needs = Vec::new();
    if orientation == PageOrientation::MostlyVertical {
        page_needs.push(Need::Vertical);
    }
    if hanja_flag == HanjaFlag::Flagged {
        if language.code == Language::Ko {
            page_needs.push(Need::Hanja);
        } else {
            // A page whose text turned out not to be Korean is no Korean-with-Hanja page.
            for region in &mut regions {
                if region.needs == Some(Need::Hanja) {
                    region.needs = None;
                }
            }
        }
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
        probe_samples: probe_run.samples,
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
