//! Whole-page Korean+Hanja dropped-glyph detection for Tier 2 escalation.

use crate::assign::LineQuad;
use crate::ctc::DEFAULT_TEXT_SCORE;
use crate::language::{ProbeSample, RecLineOutput, ScriptCounts, is_han};
use crate::layout::LayoutRegion;

/// Signals collected on a Korean page to decide whether it contains dropped Hanja glyphs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HanjaSignals {
    /// Total prose/text lines detected on the page.
    pub prose_lines: usize,
    /// Fraction of prose lines whose `PP-OCRv5` Korean confidence fell below 0.85.
    pub low_conf_line_ratio: f32,
    /// Mean `PP-OCRv5` Korean confidence across prose lines.
    pub mean_prose_conf: f32,
    /// Mean recognized characters per square-em box width (`chars / (width / height)`).
    pub char_density: f32,
    /// Fraction of prose lines dropped below the recognition score threshold (0.5) or empty.
    pub dropped_line_ratio: f32,
    /// Number of high-confidence (`>= 0.85`) Hanzi characters found when probing with `PP-OCRv6`.
    pub probe_confident_han: usize,
    /// Ratio of high-confidence Hanzi characters to total native characters in probe lines.
    pub probe_han_ratio: f32,
}

/// Evaluates whether a Korean page shows dropped-glyph / Hanja signals requiring whole-page
/// Tier 2 escalation.
///
/// Combines dropped-glyph signals from `PP-OCRv5` Korean (low line confidence, dropped boxes,
/// low recognized character density relative to box width) with high-confidence Hanzi glyphs
/// observed by `PP-OCRv6` during the dual-model language probe.
pub fn should_flag_hanja(signals: HanjaSignals) -> bool {
    if signals.prose_lines < 3 {
        return false;
    }
    // Strong direct confirmation: PP-OCRv6 recognized dense, high-confidence Hanja glyphs
    // on probe lines even when PP-OCRv5 Korean silently dropped them into CTC blanks.
    let strong_probe_hanja = signals.probe_confident_han >= 12 && signals.probe_han_ratio >= 0.10;

    // Moderate probe confirmation paired with depressed Korean confidence.
    let moderate_probe_hanja = signals.probe_confident_han >= 6
        && signals.probe_han_ratio >= 0.05
        && (signals.mean_prose_conf < 0.94 || signals.low_conf_line_ratio >= 0.12);

    // Pure classic dropped-glyph fallback when probe lines missed Hanja blocks.
    let classic_dropped_glyphs = signals.mean_prose_conf < 0.84
        && signals.low_conf_line_ratio >= 0.35
        && (signals.char_density < 0.85 || signals.dropped_line_ratio >= 0.10);

    strong_probe_hanja || moderate_probe_hanja || classic_dropped_glyphs
}

/// Counts Hanzi characters recognized with confidence `>= min_conf` across probe samples.
pub fn count_confident_han_in_probes(samples: &[ProbeSample], min_conf: f32) -> (usize, usize) {
    let mut confident_han = 0_usize;
    let mut total_native = 0_usize;
    for sample in samples {
        let mut line_han = 0_usize;
        for (ch, &conf) in sample.cjk.text.chars().zip(&sample.cjk.char_confs) {
            if is_han(ch) && conf >= min_conf {
                line_han += 1;
            }
        }
        confident_han += line_han;
        let ko_hangul = ScriptCounts::from_text(&sample.ko.text).hangul;
        total_native += ko_hangul + line_han;
    }
    (confident_han, total_native)
}

/// The per-line slices given to [`compute_hanja_signals`] are not one entry a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{lines} lines, but {assignments} assignments and {outputs} outputs")]
pub struct LineCountMismatch {
    /// Lines given.
    pub lines: usize,
    /// Region assignments given.
    pub assignments: usize,
    /// Recognizer outputs given.
    pub outputs: usize,
}

/// Aggregates [`HanjaSignals`] across all prose lines on a Korean page.
///
/// # Errors
///
/// [`LineCountMismatch`] unless `assignments` and `outputs` hold one entry for each of
/// `lines` (an output of `None` is a line not read).
pub fn compute_hanja_signals(
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
    outputs: &[Option<RecLineOutput>],
    probe_samples: &[ProbeSample],
) -> Result<HanjaSignals, LineCountMismatch> {
    if assignments.len() != lines.len() || outputs.len() != lines.len() {
        return Err(LineCountMismatch {
            lines: lines.len(),
            assignments: assignments.len(),
            outputs: outputs.len(),
        });
    }
    let mut prose_lines = 0_usize;
    let mut low_conf_lines = 0_usize;
    let mut dropped_lines = 0_usize;
    let mut conf_sum = 0.0_f32;
    let mut char_sum = 0_usize;
    let mut em_width_sum = 0.0_f32;

    for (idx, line) in lines.iter().enumerate() {
        let is_prose = match assignments[idx].and_then(|reg_idx| regions.get(reg_idx)) {
            Some(reg) => reg.is_prose_text(),
            None => regions.is_empty(),
        };
        if !is_prose {
            continue;
        }
        let Some(rec) = outputs[idx].as_ref() else {
            continue;
        };
        prose_lines += 1;
        conf_sum += rec.mean_conf;
        if rec.mean_conf < 0.85 {
            low_conf_lines += 1;
        }
        let non_space = rec.text.chars().filter(|ch| !ch.is_whitespace()).count();
        if non_space == 0 || rec.mean_conf < DEFAULT_TEXT_SCORE {
            dropped_lines += 1;
        }
        char_sum += non_space;
        let em_w = (line.width() / line.height().max(1.0)).max(1.0);
        em_width_sum += em_w;
    }

    let (probe_confident_han, probe_total_native) =
        count_confident_han_in_probes(probe_samples, 0.85);
    let prose_f = usize_to_f32(prose_lines.max(1));
    Ok(HanjaSignals {
        prose_lines,
        low_conf_line_ratio: usize_to_f32(low_conf_lines) / prose_f,
        mean_prose_conf: if prose_lines > 0 {
            conf_sum / prose_f
        } else {
            1.0
        },
        char_density: if em_width_sum > 0.0 {
            usize_to_f32(char_sum) / em_width_sum
        } else {
            0.0
        },
        dropped_line_ratio: usize_to_f32(dropped_lines) / prose_f,
        probe_confident_han,
        probe_han_ratio: if probe_total_native > 0 {
            usize_to_f32(probe_confident_han) / usize_to_f32(probe_total_native)
        } else {
            0.0
        },
    })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "page line/character counts fit cleanly in f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}
