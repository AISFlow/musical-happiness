//! Model-backed accuracy, language-selection, Hanja-flag, and speed tests (`#[ignore]`).
//!
//! Run locally with models in `target/ocr-lane/`:
//! ```sh
//! CARGO_BUILD_JOBS=3 cargo test --release -p fvoci-ocr-lane --test model_accuracy -- --ignored --nocapture --test-threads=1
//! ```
//!
//! `OCR_EVAL_MODES` (comma-separated `withheld`, `oracle`, `hinted`, `wrong_hint`; all by default)
//! picks the corpus modes, so each can run in its own process; `OCR_EVAL_FILTER` keeps only
//! the pages whose id contains it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use fvoci_ocr_lane::engine::{
    EngineConfig, LanguageChoice, ModelPaths, OnnxEngine, PageRecognizer as _,
};
use fvoci_ocr_lane::hanja::HanjaSignals;
use fvoci_ocr_lane::image_guard::{ImageLimits, decode_rgb};
use fvoci_ocr_lane::language::{ProbeSample, RecLineOutput};
use fvoci_ocr_lane::types::{Language, Need, PageResponse};

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    id: String,
    dataset: String,
    lang: String,
    #[serde(default)]
    kinds: Vec<String>,
    image: String,
}

#[derive(Debug, Serialize)]
struct PredictionRow {
    id: String,
    text: String,
    elapsed_s: f64,
    detected_lang: String,
    lang_confidence: f32,
    page_needs: Vec<Need>,
    region_needs: Vec<Need>,
    regions: usize,
}

/// One recognizer's output on a probe line, as recorded for the CI tests.
#[derive(Debug, Serialize)]
struct RecordedLine {
    text: String,
    mean_conf: f32,
    char_confs: Vec<f32>,
}

impl From<&RecLineOutput> for RecordedLine {
    fn from(line: &RecLineOutput) -> Self {
        Self {
            text: line.text.clone(),
            mean_conf: line.mean_conf,
            char_confs: line.char_confs.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
struct RecordedSample {
    ko: RecordedLine,
    cjk: RecordedLine,
}

#[derive(Debug, Serialize)]
struct RecordedSignals {
    prose_lines: usize,
    low_conf_line_ratio: f32,
    mean_prose_conf: f32,
    char_density: f32,
    dropped_line_ratio: f32,
    probe_confident_han: usize,
    probe_han_ratio: f32,
}

impl From<HanjaSignals> for RecordedSignals {
    fn from(sig: HanjaSignals) -> Self {
        Self {
            prose_lines: sig.prose_lines,
            low_conf_line_ratio: sig.low_conf_line_ratio,
            mean_prose_conf: sig.mean_prose_conf,
            char_density: sig.char_density,
            dropped_line_ratio: sig.dropped_line_ratio,
            probe_confident_han: sig.probe_confident_han,
            probe_han_ratio: sig.probe_han_ratio,
        }
    }
}

/// What the language choice and the Hanja flag read on one page, for the CI tests.
#[derive(Debug, Serialize)]
struct ProbeRecord {
    id: String,
    lang: String,
    kinds: Vec<String>,
    detected_lang: String,
    page_needs: Vec<Need>,
    page_text_chars: usize,
    samples: Vec<RecordedSample>,
    hanja_signals: Option<RecordedSignals>,
}

#[derive(Debug, Serialize)]
struct ProseRow {
    id: String,
    text: String,
    elapsed_s: f64,
}

#[derive(Debug, Default)]
struct CorpusStats {
    lang_total: BTreeMap<String, usize>,
    lang_wrong: BTreeMap<String, usize>,
    hanja_hits: usize,
    hanja_misses: usize,
    hanja_false_alarms: usize,
    hanja_true_negatives: usize,
    max_non_hanja_probe_han: usize,
    /// The fewest confident Han a Hanja page's probe found, once one was seen.
    min_hanja_probe_han: Option<usize>,
    total_s: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HintMode {
    /// No hint: the lane decides alone.
    Withheld,
    /// The manifest's language, forced: the bake-off's setting.
    Oracle,
    /// The manifest's language as a hint: what the server sends when it knows the language.
    Hinted,
    /// A wrong hint, which strong evidence must overrule.
    WrongHint,
}

impl HintMode {
    const fn name(self) -> &'static str {
        match self {
            Self::Withheld => "withheld",
            Self::Oracle => "oracle",
            Self::Hinted => "hinted",
            Self::WrongHint => "wrong_hint",
        }
    }
}

fn selected_modes() -> Vec<HintMode> {
    let all = [
        HintMode::Withheld,
        HintMode::Oracle,
        HintMode::Hinted,
        HintMode::WrongHint,
    ];
    let list = match std::env::var("OCR_EVAL_MODES") {
        Err(std::env::VarError::NotPresent) => return all.to_vec(),
        Err(error) => panic!("OCR_EVAL_MODES: {error}"),
        Ok(list) => list,
    };
    // Every name must be a mode: a typo is refused, not run as no mode at all.
    let mut modes = Vec::new();
    for name in list.split(',').map(str::trim) {
        let mode = all
            .into_iter()
            .find(|mode| mode.name() == name)
            .unwrap_or_else(|| {
                panic!("OCR_EVAL_MODES: {name:?} is no mode (withheld, oracle, hinted, wrong_hint)")
            });
        if !modes.contains(&mode) {
            modes.push(mode);
        }
    }
    modes
}

fn lane_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target/ocr-lane")
}

/// Loads the models the image pins (`models/canonical/` holds them under the image's names).
fn load_engine() -> OnnxEngine {
    let root = lane_root();
    let config = EngineConfig {
        intra_threads: 3,
        ..EngineConfig::default()
    };
    OnnxEngine::load(
        root.join("ort/libonnxruntime.so"),
        &ModelPaths::in_dir(root.join("models/canonical")),
        config,
    )
    .expect("ONNX models load cleanly")
}

fn read_manifest(path: &Path) -> Vec<ManifestEntry> {
    let file = File::open(path).expect("manifest.jsonl opens");
    BufReader::new(file)
        .lines()
        .map(|line| {
            let text = line.expect("manifest line reads");
            serde_json::from_str::<ManifestEntry>(&text).expect("manifest json parses")
        })
        .collect()
}

fn choice_for_mode(true_lang: Language, mode: HintMode) -> LanguageChoice {
    match mode {
        HintMode::Withheld => LanguageChoice::Detect(None),
        HintMode::Oracle => LanguageChoice::Forced(true_lang),
        HintMode::Hinted => LanguageChoice::Detect(Some(true_lang)),
        HintMode::WrongHint => LanguageChoice::Detect(Some(match true_lang {
            Language::Ko => Language::Ja,
            Language::Ja | Language::Zh | Language::Latin => Language::Ko,
        })),
    }
}

fn verify_vertical_suppression(entry_id: &str, resp: &PageResponse) {
    for region in &resp.regions {
        if region.label == "vertical_text" {
            assert!(
                region.text.is_empty(),
                "vertical_text region must emit empty text on {entry_id}"
            );
            assert_eq!(
                region.needs,
                Some(Need::Vertical),
                "vertical_text must carry needs=vertical on {entry_id}"
            );
        }
    }
}

fn extract_korean_prose(resp: &PageResponse) -> String {
    resp.regions
        .iter()
        .filter(|r| {
            r.needs != Some(Need::Table)
                && r.needs != Some(Need::Formula)
                && r.needs != Some(Need::Vertical)
                && r.label != "table"
                && r.label != "display_formula"
                && r.label != "inline_formula"
                && !r.text.is_empty()
        })
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Writes a line of the evaluation's log; a log that cannot be written fails the run.
fn log_line(message: &str) {
    let mut err = std::io::stderr().lock();
    writeln!(err, "{message}").expect("writing the evaluation log to stderr");
}

fn usize_to_f64(value: usize) -> f64 {
    f64::from(u32::try_from(value).expect("corpus count fits in u32"))
}

fn run_corpus_mode(
    engine: &OnnxEngine,
    manifest: &[ManifestEntry],
    mode: HintMode,
    results: &Path,
) {
    let cancel = AtomicBool::new(false);
    let name = mode.name();
    let create =
        |file: String| BufWriter::new(File::create(results.join(file)).expect("create jsonl"));
    let mut writer = create(format!("lane_{name}.jsonl"));
    let mut prose_writer =
        (mode == HintMode::Withheld).then(|| create(format!("lane_{name}_prose_ko.jsonl")));
    let mut probe_writer =
        (mode == HintMode::Withheld).then(|| create(format!("lane_{name}_probes.jsonl")));
    let mut stats = CorpusStats::default();

    for (idx, entry) in manifest.iter().enumerate() {
        let bytes = fs::read(&entry.image).expect("corpus image reads");
        let rgb = decode_rgb(&bytes, ImageLimits::default()).expect("corpus image decodes");
        let true_lang: Language = entry.lang.parse().expect("valid manifest language");
        let choice = choice_for_mode(true_lang, mode);

        let start = Instant::now();
        let detailed = engine
            .recognize_page_detailed(&rgb, choice, &cancel)
            .expect("page recognition succeeds");
        let elapsed = start.elapsed().as_secs_f64();
        stats.total_s += elapsed;
        if let Some(pw) = probe_writer.as_mut() {
            write_probe_record(
                pw,
                entry,
                &detailed.response,
                &detailed.probe_samples,
                detailed.hanja_signals,
            );
        }
        let resp = detailed.response;
        verify_vertical_suppression(&entry.id, &resp);

        *stats.lang_total.entry(entry.lang.clone()).or_insert(0) += 1;
        if resp.language.code != true_lang {
            *stats.lang_wrong.entry(entry.lang.clone()).or_insert(0) += 1;
            log_line(&format!(
                "  [{mode:?}] WRONG LANG: {} true={} got={} (conf={:.3}, src={:?})",
                entry.id,
                entry.lang,
                resp.language.code,
                resp.language.confidence,
                resp.language.source
            ));
        }
        record_hanja_audit(&mut stats, entry, &resp, detailed.hanja_signals, mode);
        write_prediction_rows(&mut writer, prose_writer.as_mut(), entry, &resp, elapsed);

        if (idx + 1) % 30 == 0 || idx + 1 == manifest.len() {
            log_line(&format!(
                "  [{mode:?}] {}/{} mean={:.2}s/pg",
                idx + 1,
                manifest.len(),
                stats.total_s / usize_to_f64(idx + 1)
            ));
        }
    }

    writer.flush().expect("flush output");
    for mut extra in [prose_writer, probe_writer].into_iter().flatten() {
        extra.flush().expect("flush output");
    }
    print_summary(mode, &stats);
}

fn write_probe_record(
    writer: &mut BufWriter<File>,
    entry: &ManifestEntry,
    resp: &PageResponse,
    samples: &[ProbeSample],
    signals: Option<HanjaSignals>,
) {
    let record = ProbeRecord {
        id: entry.id.clone(),
        lang: entry.lang.clone(),
        kinds: entry.kinds.clone(),
        detected_lang: resp.language.code.as_code().to_owned(),
        page_needs: resp.page_needs.clone(),
        page_text_chars: resp.text.chars().count(),
        samples: samples
            .iter()
            .map(|sample| RecordedSample {
                ko: RecordedLine::from(&sample.ko),
                cjk: RecordedLine::from(&sample.cjk),
            })
            .collect(),
        hanja_signals: signals.map(RecordedSignals::from),
    };
    serde_json::to_writer(&mut *writer, &record).expect("write probe record");
    writeln!(writer).expect("write newline");
}

fn record_hanja_audit(
    stats: &mut CorpusStats,
    entry: &ManifestEntry,
    resp: &PageResponse,
    signals: Option<fvoci_ocr_lane::hanja::HanjaSignals>,
    mode: HintMode,
) {
    if entry.lang != "ko" {
        return;
    }
    let is_hanja = entry.kinds.iter().any(|kind| kind == "mixed_hanja");
    let flagged = resp.page_needs.contains(&Need::Hanja);
    match (is_hanja, flagged) {
        (true, true) => stats.hanja_hits += 1,
        (true, false) => stats.hanja_misses += 1,
        (false, true) => stats.hanja_false_alarms += 1,
        (false, false) => stats.hanja_true_negatives += 1,
    }
    if let Some(sig) = signals {
        if is_hanja {
            stats.min_hanja_probe_han = Some(
                stats
                    .min_hanja_probe_han
                    .map_or(sig.probe_confident_han, |min| {
                        min.min(sig.probe_confident_han)
                    }),
            );
        } else {
            stats.max_non_hanja_probe_han =
                stats.max_non_hanja_probe_han.max(sig.probe_confident_han);
        }
        if matches!(mode, HintMode::Withheld) && (is_hanja || flagged) {
            log_line(&format!(
                "  [hanja] {} truth={} flag={} prose={} conf={:.3} low={:.3} dens={:.3} drop={:.3} p_han={} p_rat={:.3}",
                entry.id,
                is_hanja,
                flagged,
                sig.prose_lines,
                sig.mean_prose_conf,
                sig.low_conf_line_ratio,
                sig.char_density,
                sig.dropped_line_ratio,
                sig.probe_confident_han,
                sig.probe_han_ratio
            ));
        }
    }
}

fn write_prediction_rows(
    writer: &mut BufWriter<File>,
    prose_writer: Option<&mut BufWriter<File>>,
    entry: &ManifestEntry,
    resp: &PageResponse,
    elapsed: f64,
) {
    let mut region_needs: Vec<Need> = resp.regions.iter().filter_map(|r| r.needs).collect();
    region_needs.sort_by_key(|need| format!("{need:?}"));
    region_needs.dedup();
    let row = PredictionRow {
        id: entry.id.clone(),
        text: resp.text.clone(),
        elapsed_s: elapsed,
        detected_lang: resp.language.code.as_code().to_owned(),
        lang_confidence: resp.language.confidence,
        page_needs: resp.page_needs.clone(),
        region_needs,
        regions: resp.regions.len(),
    };
    serde_json::to_writer(&mut *writer, &row).expect("write prediction row");
    writeln!(writer).expect("write newline");

    if let Some(pw) = prose_writer
        && entry.lang == "ko"
        && entry.dataset == "oa_papers"
    {
        let prose_row = ProseRow {
            id: entry.id.clone(),
            text: extract_korean_prose(resp),
            elapsed_s: elapsed,
        };
        serde_json::to_writer(&mut *pw, &prose_row).expect("write prose row");
        writeln!(pw).expect("write newline");
    }
}

fn print_summary(mode: HintMode, stats: &CorpusStats) {
    log_line(&format!("\n=== Summary [{mode:?}] ==="));
    for (lang, &total) in &stats.lang_total {
        let wrong = stats.lang_wrong.get(lang).copied().unwrap_or(0);
        log_line(&format!(
            "  lang={lang}: wrong={wrong}/{total} ({:.2}%)",
            usize_to_f64(wrong) * 100.0 / usize_to_f64(total)
        ));
    }
    log_line(&format!(
        "  hanja (KO): hits={} misses={} false_alarms={} true_neg={} (min_hanja_probe_han={:?} max_non_hanja_probe_han={})",
        stats.hanja_hits,
        stats.hanja_misses,
        stats.hanja_false_alarms,
        stats.hanja_true_negatives,
        stats.min_hanja_probe_han,
        stats.max_non_hanja_probe_han
    ));
}

#[test]
#[ignore = "requires ONNX models and corpus in target/ocr-lane/"]
fn evaluate_full_corpus_in_every_hint_mode() {
    // The settings first, so a wrong one stops the run before a model loads or a result
    // file is truncated.
    let modes = selected_modes();
    let root = lane_root();
    let mut manifest = read_manifest(&root.join("data/corpus/manifest.jsonl"));
    if let Ok(filter) = std::env::var("OCR_EVAL_FILTER") {
        manifest.retain(|entry| entry.id.contains(&filter));
        assert!(
            !manifest.is_empty(),
            "OCR_EVAL_FILTER {filter:?} matches no page"
        );
    }
    let engine = load_engine();
    let results = root.join("results");
    fs::create_dir_all(&results).expect("create results dir");

    for mode in modes {
        run_corpus_mode(&engine, &manifest, mode, &results);
    }
}

#[test]
#[ignore = "requires ONNX models and speed10 in target/ocr-lane/"]
fn benchmark_speed10_local() {
    let root = lane_root();
    let speed_dir = root.join("data/speed10");
    let engine = load_engine();
    let cancel = AtomicBool::new(false);

    let mut pages: Vec<PathBuf> = fs::read_dir(&speed_dir)
        .expect("read speed10 dir")
        .map(|entry| {
            entry
                .unwrap_or_else(|error| panic!("reading {}: {error}", speed_dir.display()))
                .path()
        })
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "png" | "jpg"))
        })
        .collect();
    pages.sort();
    assert_eq!(pages.len(), 10, "expected 10 fixed speed10 pages");

    let warm_bytes = fs::read(&pages[0]).expect("read warmup image");
    let warm_rgb = decode_rgb(&warm_bytes, ImageLimits::default()).expect("decode warmup");
    let _ = engine
        .recognize_page(&warm_rgb, None, &cancel)
        .expect("warmup succeeds");

    let mut times = Vec::with_capacity(pages.len());
    for (idx, path) in pages.iter().enumerate() {
        let bytes = fs::read(path).expect("read page");
        let start = Instant::now();
        let rgb = decode_rgb(&bytes, ImageLimits::default()).expect("decode page");
        let resp = engine
            .recognize_page(&rgb, None, &cancel)
            .expect("recognize page");
        let dt = start.elapsed().as_secs_f64();
        times.push(dt);
        log_line(&format!(
            "  [{:2}/10] {:48} {:5.2}s lang={} lay={}ms det={}ms probe={}ms rec={}ms needs={:?}",
            idx + 1,
            path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            dt,
            resp.language.code,
            resp.timings_ms.layout,
            resp.timings_ms.detect,
            resp.timings_ms.language_probe,
            resp.timings_ms.recognize,
            resp.page_needs
        ));
    }

    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / usize_to_f64(times.len());
    let median = f64::midpoint(sorted[4], sorted[5]);
    log_line(&format!(
        "\nspeed10 local (3 threads): mean={mean:.2}s median={median:.2}s min={:.2}s max={:.2}s",
        sorted[0], sorted[9]
    ));
}
