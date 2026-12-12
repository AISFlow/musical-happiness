//! The language choice and the Korean+Hanja flag, replayed on what the engines recorded on
//! the frozen corpus (no models needed; CI runs these).
//!
//! `tests/fixtures/` is made by `target/ocr-lane/scripts/make_fixtures.py` from the record
//! that the model test writes (`results/lane_withheld_probes.jsonl`). Probe text is reduced
//! to its script classes, all the choice reads: `가` Hangul, `あ` Kana, `一` Han, `a` an
//! ASCII letter or digit, `.` anything else. Confidences are in thousandths.

use serde::Deserialize;

use fvoci_ocr_lane::hanja::{HanjaSignals, should_flag_hanja};
use fvoci_ocr_lane::language::{
    ProbeSample, RecLineOutput, RecognizerFamily, ScriptCounts, decide_from_probes,
    finalize_language,
};
use fvoci_ocr_lane::layout::PageOrientation;
use fvoci_ocr_lane::types::{Language, LanguageSource};

/// The `KoOCR` statistics page that was scanned on its side: neither recognizer reads three
/// characters of any script with confidence, so only a hint can name its language.
const PAGE_ON_ITS_SIDE: &str = "koocr_kostat_wide__11814_434241_p055";

/// A vertical Japanese page: its only probe line is a horizontal running header, so the
/// probe cannot decide, and the layout's orientation names the page Japanese.
const VERTICAL_PAGE: &str = "ja_vert_tsurumi_chikufu_p04_200dpi_clean";

#[derive(Debug, Deserialize)]
struct RecordedLine {
    text: String,
    mean: u16,
    confs: Vec<u16>,
}

#[derive(Debug, Deserialize)]
struct RecordedSample {
    ko: RecordedLine,
    cjk: RecordedLine,
}

#[derive(Debug, Deserialize)]
struct ProbePage {
    id: String,
    lang: String,
    samples: Vec<RecordedSample>,
}

#[derive(Debug, Deserialize)]
struct SignalPage {
    id: String,
    hanja_page: bool,
    prose_lines: usize,
    low_conf_line_ratio: f32,
    mean_prose_conf: f32,
    char_density: f32,
    dropped_line_ratio: f32,
    probe_confident_han: usize,
    probe_han_ratio: f32,
}

impl SignalPage {
    const fn signals(&self) -> HanjaSignals {
        HanjaSignals {
            prose_lines: self.prose_lines,
            low_conf_line_ratio: self.low_conf_line_ratio,
            mean_prose_conf: self.mean_prose_conf,
            char_density: self.char_density,
            dropped_line_ratio: self.dropped_line_ratio,
            probe_confident_han: self.probe_confident_han,
            probe_han_ratio: self.probe_han_ratio,
        }
    }
}

fn thousandths(value: u16) -> f32 {
    f32::from(value) / 1000.0
}

fn line(recorded: &RecordedLine) -> RecLineOutput {
    RecLineOutput {
        text: recorded.text.clone(),
        mean_conf: thousandths(recorded.mean),
        char_confs: recorded.confs.iter().copied().map(thousandths).collect(),
    }
}

fn probe_pages() -> Vec<ProbePage> {
    serde_json::from_str(include_str!("fixtures/probe_outputs.json"))
        .expect("probe_outputs.json parses")
}

fn samples(page: &ProbePage) -> Vec<ProbeSample> {
    page.samples
        .iter()
        .map(|sample| ProbeSample {
            ko: line(&sample.ko),
            cjk: line(&sample.cjk),
        })
        .collect()
}

fn truth(page: &ProbePage) -> Language {
    page.lang.parse().expect("the manifest's language parses")
}

const fn family(language: Language) -> RecognizerFamily {
    match language {
        Language::Ko => RecognizerFamily::Korean,
        Language::Ja | Language::Zh | Language::Latin => RecognizerFamily::CjkLatin,
    }
}

const fn wrong_hint(language: Language) -> Language {
    match language {
        Language::Ko => Language::Ja,
        Language::Ja | Language::Zh | Language::Latin => Language::Ko,
    }
}

#[test]
fn recorded_pages_are_read_with_their_languages_recognizer_without_a_hint() {
    for page in probe_pages() {
        let decision = decide_from_probes(&samples(&page), None);
        if page.id == VERTICAL_PAGE {
            assert_ne!(
                decision.guess.source,
                LanguageSource::Detected,
                "{}: a header line alone decides nothing",
                page.id
            );
            let language = finalize_language(
                &decision,
                ScriptCounts::default(),
                PageOrientation::MostlyVertical,
                None,
            );
            assert_eq!(
                language.code,
                Language::Ja,
                "{}: vertical is Japanese",
                page.id
            );
            continue;
        }
        if page.id == PAGE_ON_ITS_SIDE {
            assert_eq!(
                decision.guess.source,
                LanguageSource::Default,
                "{}: no confident script, no hint",
                page.id
            );
            continue;
        }
        assert_eq!(
            decision.family,
            family(truth(&page)),
            "{}: recognizer chosen without a hint",
            page.id
        );
        assert_eq!(
            decision.guess.source,
            LanguageSource::Detected,
            "{}: decided by the page",
            page.id
        );
    }
}

#[test]
fn a_wrong_hint_never_overrules_a_page_that_shows_its_script() {
    for page in probe_pages() {
        if page.id == PAGE_ON_ITS_SIDE {
            continue;
        }
        let hint = Some(wrong_hint(truth(&page)));
        let decision = decide_from_probes(&samples(&page), hint);
        if page.id == VERTICAL_PAGE {
            let language = finalize_language(
                &decision,
                ScriptCounts::default(),
                PageOrientation::MostlyVertical,
                hint,
            );
            assert_eq!(
                language.code,
                Language::Ja,
                "{}: a Korean hint does not make a vertical page Korean",
                page.id
            );
            continue;
        }
        assert_eq!(
            decision.family,
            family(truth(&page)),
            "{}: the page's own script beats a wrong hint",
            page.id
        );
    }
}

#[test]
fn a_hint_names_the_language_of_a_page_that_shows_no_script() {
    let pages = probe_pages();
    let page = pages
        .iter()
        .find(|page| page.id == PAGE_ON_ITS_SIDE)
        .expect("the page on its side is recorded");
    let samples = samples(page);

    let hinted = decide_from_probes(&samples, Some(Language::Ko));
    assert_eq!(hinted.family, RecognizerFamily::Korean, "the hint decides");
    assert_eq!(hinted.guess.code, Language::Ko, "the hint's language");
    assert_eq!(
        hinted.guess.source,
        LanguageSource::HintTiebreak,
        "marked as decided by the hint"
    );

    let withheld = decide_from_probes(&samples, None);
    assert_eq!(
        withheld.family,
        RecognizerFamily::CjkLatin,
        "without a hint the page falls back to the CJK recognizer"
    );
}

#[test]
fn the_hanja_flag_fires_on_the_hanja_pages_and_on_no_other_korean_page() {
    let pages: Vec<SignalPage> = serde_json::from_str(include_str!("fixtures/hanja_signals.json"))
        .expect("hanja_signals.json parses");
    let hanja_pages = pages.iter().filter(|page| page.hanja_page).count();
    assert!(hanja_pages >= 8, "the corpus's Hanja pages are recorded");
    assert!(
        pages.len() - hanja_pages >= 60,
        "the other Korean pages are recorded"
    );
    for page in &pages {
        assert_eq!(
            should_flag_hanja(page.signals()),
            page.hanja_page,
            "{}: flagged exactly when it is a Korean+Hanja page ({:?})",
            page.id,
            page.signals()
        );
    }
}
