//! Per-page language selection (with hint as a soft prior) and Korean+Hanja flagging.

use crate::assign::LineQuad;
use crate::layout::{LayoutRegion, PageOrientation};
use crate::types::{Language, LanguageGuess, LanguageSource};

/// Number of lines probed in pass 1 with both recognizers (1 single ONNX batch of 6).
pub const MAX_PROBE_LINES: usize = 6;

/// Number of additional lines probed in pass 2 if pass 1 saw only digits/Latin.
pub const FALLBACK_PROBE_LINES: usize = 6;

/// Soft confidence bonus given to a hinted recognizer family (never overrides strong evidence).
const HINT_CONFIDENCE_PRIOR: f32 = 0.03;

/// Minimum weighted native-script characters required for a confident visual decision.
const MIN_NATIVE_CHARS_FOR_DECISION: usize = 3;

/// Minimum Kana count or Kana fraction of CJK+Kana text to classify a CJK page as Japanese.
const MIN_KANA_COUNT: usize = 3;
const MIN_KANA_RATIO: f32 = 0.03;

/// Minimum Han/CJK ideograph count to classify a CJK page as Chinese when Kana is absent.
const MIN_HAN_COUNT: usize = 3;

/// Recognition model family selected for full-page line recognition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecognizerFamily {
    /// `PP-OCRv5` Korean mobile recognizer (Hangul + Latin).
    Korean,
    /// `PP-OCRv6` small multilingual recognizer (Japanese + Chinese + Latin).
    CjkLatin,
}

/// Output of recognizing one line box (text + per-character confidences).
#[derive(Debug, Clone, PartialEq)]
pub struct RecLineOutput {
    /// Decoded string for the line.
    pub text: String,
    /// Mean character confidence in `[0.0, 1.0]`.
    pub mean_conf: f32,
    /// Per-character confidence scores aligned with `text.chars()`.
    pub char_confs: Vec<f32>,
}

/// Paired outputs of running both recognizers on one probe line.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeSample {
    /// Output from `PP-OCRv5` Korean.
    pub ko: RecLineOutput,
    /// Output from `PP-OCRv6` small.
    pub cjk: RecLineOutput,
}

/// Result of the dual-model language probe (decides which recognizer reads the remaining lines).
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeDecision {
    /// Chosen recognizer family.
    pub family: RecognizerFamily,
    /// Initial language estimate before full-page text is available.
    pub guess: LanguageGuess,
}

/// Character script tallies for a piece of text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptCounts {
    /// Hangul syllables (`U+AC00..=U+D7A3`) and Jamo.
    pub hangul: usize,
    /// Hiragana and Katakana.
    pub kana: usize,
    /// CJK Unified Ideographs (Hanzi / Kanji / Hanja).
    pub han: usize,
    /// ASCII letters and digits.
    pub latin_or_digit: usize,
}

impl ScriptCounts {
    /// Counts scripts across `text`.
    pub fn from_text(text: &str) -> Self {
        let mut counts = Self::default();
        for ch in text.chars() {
            if is_hangul(ch) {
                counts.hangul += 1;
            } else if is_kana(ch) {
                counts.kana += 1;
            } else if is_han(ch) {
                counts.han += 1;
            } else if ch.is_ascii_alphanumeric() {
                counts.latin_or_digit += 1;
            }
        }
        counts
    }

    /// Total non-ASCII CJK/Kana characters.
    pub const fn cjk_total(self) -> usize {
        self.kana + self.han
    }
}

/// Selects up to `max_probes` line indices spread across the page for dual-model probing.
pub fn select_probe_indices(
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
    max_probes: usize,
) -> Vec<usize> {
    if lines.is_empty() || max_probes == 0 {
        return Vec::new();
    }
    let mut eligible: Vec<(usize, f32)> = lines
        .iter()
        .enumerate()
        .filter(|&(idx, line)| {
            is_probe_active(idx, assignments, regions)
                && line.width() >= 48.0
                && line.width() / line.height().max(1.0) >= 2.0
        })
        .map(|(idx, line)| (idx, line.width()))
        .collect();
    if eligible.is_empty() {
        eligible = lines
            .iter()
            .enumerate()
            .filter(|&(idx, _)| is_probe_active(idx, assignments, regions))
            .map(|(idx, line)| (idx, line.width()))
            .collect();
    }
    if eligible.len() <= max_probes {
        return eligible.into_iter().map(|(idx, _)| idx).collect();
    }
    let total = eligible.len();
    (0..max_probes)
        .filter_map(|slot| {
            let start = (slot * total) / max_probes;
            let end = (((slot + 1) * total) / max_probes)
                .max(start + 1)
                .min(total);
            eligible[start..end]
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|&(idx, _)| idx)
        })
        .collect()
}

/// Selects up to `max_probes` additional lines (not in `already_probed`) when pass 1
/// contained only digits/Latin, preferring top-of-page headers and left-side stub labels.
pub fn select_fallback_probe_indices(
    lines: &[LineQuad],
    assignments: &[Option<usize>],
    regions: &[LayoutRegion],
    already_probed: &[usize],
    max_probes: usize,
) -> Vec<usize> {
    if lines.is_empty() || max_probes == 0 {
        return Vec::new();
    }
    let mut cands: Vec<(usize, f32, f32)> = lines
        .iter()
        .enumerate()
        .filter(|&(idx, line)| {
            !already_probed.contains(&idx)
                && is_probe_active(idx, assignments, regions)
                && line.width() >= 24.0
        })
        .map(|(idx, line)| {
            let [x1, y1, _, _] = line.aabb();
            (idx, y1, x1)
        })
        .collect();
    let mut picked = Vec::with_capacity(max_probes);
    cands.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
    picked.extend(cands.iter().take(max_probes / 2).map(|&(idx, _, _)| idx));
    cands.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.1.total_cmp(&b.1)));
    for &(idx, _, _) in &cands {
        if picked.len() >= max_probes {
            break;
        }
        if !picked.contains(&idx) {
            picked.push(idx);
        }
    }
    picked
}

fn is_probe_active(idx: usize, assignments: &[Option<usize>], regions: &[LayoutRegion]) -> bool {
    assignments
        .get(idx)
        .copied()
        .flatten()
        .and_then(|reg_idx| regions.get(reg_idx))
        .is_none_or(|reg| !reg.is_vertical() && !reg.is_skipped_image())
}

/// Returns true if the probe samples contain enough native-script (Hangul/Kana/Han)
/// characters to decide script visually without a fallback pass.
pub fn has_native_script_evidence(samples: &[ProbeSample]) -> bool {
    let mut ko_native = 0_usize;
    let mut cjk_native = 0_usize;
    for sample in samples {
        ko_native += ScriptCounts::from_text(&sample.ko.text).hangul;
        cjk_native += ScriptCounts::from_text(&sample.cjk.text).cjk_total();
    }
    ko_native.max(cjk_native) >= MIN_NATIVE_CHARS_FOR_DECISION
}

/// Decides whether to recognize the page with `PP-OCRv5` Korean or `PP-OCRv6` small from
/// paired probe samples and an optional soft hint.
///
/// The hint is NEVER trusted blindly: it contributes only a tiny confidence tie-break
/// (`HINT_CONFIDENCE_PRIOR`) or breaks ties when probe lines contain only Latin/digits.
pub fn decide_from_probes(samples: &[ProbeSample], hint: Option<Language>) -> ProbeDecision {
    let mut ko_weighted_conf = 0.0_f32;
    let mut ko_native_chars = 0_usize;
    let mut cjk_weighted_conf = 0.0_f32;
    let mut cjk_native_chars = 0_usize;
    let mut total_kana = 0_usize;
    let mut total_han = 0_usize;
    let mut informative_ko_advantage = 0.0_f32;
    let mut informative_weight = 0.0_f32;

    for sample in samples {
        let ko_counts = ScriptCounts::from_text(&sample.ko.text);
        let cjk_counts = ScriptCounts::from_text(&sample.cjk.text);
        total_kana += cjk_counts.kana;
        total_han += cjk_counts.han;

        let line_ko_native = ko_counts.hangul;
        let line_cjk_native = cjk_counts.cjk_total();
        if line_ko_native > 0 {
            ko_native_chars += line_ko_native;
            ko_weighted_conf += native_char_conf_sum(&sample.ko, is_hangul);
        }
        if line_cjk_native > 0 {
            cjk_native_chars += line_cjk_native;
            cjk_weighted_conf += native_char_conf_sum(&sample.cjk, |ch| is_kana(ch) || is_han(ch));
        }
        let line_native = line_ko_native.max(line_cjk_native);
        if line_native > 0 {
            let weight = usize_to_f32(line_native);
            informative_ko_advantage += (sample.ko.mean_conf - sample.cjk.mean_conf) * weight;
            informative_weight += weight;
        }
    }

    let ko_mean = if ko_native_chars > 0 {
        ko_weighted_conf / usize_to_f32(ko_native_chars)
    } else {
        0.0
    };
    let cjk_mean = if cjk_native_chars > 0 {
        cjk_weighted_conf / usize_to_f32(cjk_native_chars)
    } else {
        0.0
    };

    if ko_native_chars.max(cjk_native_chars) < MIN_NATIVE_CHARS_FOR_DECISION {
        return decide_when_script_ambiguous(hint, total_kana, total_han);
    }

    let hint_delta = match hint {
        Some(Language::Ko) => HINT_CONFIDENCE_PRIOR,
        Some(Language::Ja | Language::Zh | Language::Latin) => -HINT_CONFIDENCE_PRIOR,
        None => 0.0,
    };

    // Combine direct native-script character confidence with paired line confidence margin.
    let pair_margin = if informative_weight > 0.0 {
        informative_ko_advantage / informative_weight
    } else {
        0.0
    };
    let score_delta = (ko_mean - cjk_mean) * 0.5 + pair_margin * 0.5 + hint_delta;

    // Also guard against a single noisy hallucination when one side has 3x more native chars
    // at high confidence.
    let pick_ko = if ko_native_chars >= MIN_NATIVE_CHARS_FOR_DECISION && cjk_native_chars == 0 {
        true
    } else if cjk_native_chars >= MIN_NATIVE_CHARS_FOR_DECISION && ko_native_chars == 0 {
        false
    } else {
        score_delta >= 0.0
    };

    if pick_ko {
        let conf = ko_mean.clamp(0.5, 1.0);
        ProbeDecision {
            family: RecognizerFamily::Korean,
            guess: LanguageGuess {
                code: Language::Ko,
                confidence: conf,
                source: LanguageSource::Detected,
            },
        }
    } else {
        let code = classify_cjk_script(total_kana, total_han, hint);
        let conf = cjk_mean.clamp(0.5, 1.0);
        ProbeDecision {
            family: RecognizerFamily::CjkLatin,
            guess: LanguageGuess {
                code,
                confidence: conf,
                source: LanguageSource::Detected,
            },
        }
    }
}

/// Refines the page-level [`LanguageGuess`] using the complete recognized page text.
pub fn finalize_language(
    probe: &ProbeDecision,
    page_text: &str,
    orientation: PageOrientation,
    hint: Option<Language>,
) -> LanguageGuess {
    let counts = ScriptCounts::from_text(page_text);
    if orientation == PageOrientation::MostlyVertical
        && counts.hangul < MIN_NATIVE_CHARS_FOR_DECISION
    {
        // Vertical text regions were suppressed; short Kanji/numeric running headers alone
        // must not override vertical Japanese classification.
        if counts.kana > 0 {
            return LanguageGuess {
                code: Language::Ja,
                confidence: 0.95,
                source: LanguageSource::Detected,
            };
        }
        if counts.han < 20 {
            let code = match hint {
                Some(Language::Zh) => Language::Zh,
                _ => Language::Ja,
            };
            return LanguageGuess {
                code,
                confidence: 0.90,
                source: if hint == Some(Language::Zh) {
                    LanguageSource::HintTiebreak
                } else {
                    LanguageSource::Detected
                },
            };
        }
    }
    match probe.family {
        RecognizerFamily::Korean => {
            if counts.hangul >= MIN_NATIVE_CHARS_FOR_DECISION {
                LanguageGuess {
                    code: Language::Ko,
                    confidence: probe.guess.confidence,
                    source: LanguageSource::Detected,
                }
            } else if counts.latin_or_digit >= MIN_NATIVE_CHARS_FOR_DECISION {
                match hint {
                    Some(Language::Ko) => LanguageGuess {
                        code: Language::Ko,
                        confidence: probe.guess.confidence,
                        source: LanguageSource::HintTiebreak,
                    },
                    _ => LanguageGuess {
                        code: Language::Latin,
                        confidence: probe.guess.confidence,
                        source: LanguageSource::Detected,
                    },
                }
            } else {
                probe.guess.clone()
            }
        }
        RecognizerFamily::CjkLatin => {
            if counts.cjk_total() >= MIN_NATIVE_CHARS_FOR_DECISION {
                LanguageGuess {
                    code: classify_cjk_script(counts.kana, counts.han, hint),
                    confidence: probe.guess.confidence,
                    source: LanguageSource::Detected,
                }
            } else if counts.latin_or_digit >= MIN_NATIVE_CHARS_FOR_DECISION {
                LanguageGuess {
                    code: Language::Latin,
                    confidence: probe.guess.confidence,
                    source: LanguageSource::Detected,
                }
            } else {
                probe.guess.clone()
            }
        }
    }
}

fn decide_when_script_ambiguous(
    hint: Option<Language>,
    total_kana: usize,
    total_han: usize,
) -> ProbeDecision {
    match hint {
        Some(Language::Ko) => ProbeDecision {
            family: RecognizerFamily::Korean,
            guess: LanguageGuess {
                code: Language::Ko,
                confidence: 0.60,
                source: LanguageSource::HintTiebreak,
            },
        },
        Some(other @ (Language::Ja | Language::Zh | Language::Latin)) => ProbeDecision {
            family: RecognizerFamily::CjkLatin,
            guess: LanguageGuess {
                code: other,
                confidence: 0.60,
                source: LanguageSource::HintTiebreak,
            },
        },
        None => {
            let code = if total_kana > 0 {
                Language::Ja
            } else if total_han > 0 {
                Language::Zh
            } else {
                Language::Latin
            };
            ProbeDecision {
                family: RecognizerFamily::CjkLatin,
                guess: LanguageGuess {
                    code,
                    confidence: 0.50,
                    source: LanguageSource::Default,
                },
            }
        }
    }
}

fn classify_cjk_script(kana: usize, han: usize, hint: Option<Language>) -> Language {
    let total = kana + han;
    if total == 0 {
        return match hint {
            Some(Language::Ja) => Language::Ja,
            Some(Language::Zh) => Language::Zh,
            _ => Language::Latin,
        };
    }
    let kana_ratio = usize_to_f32(kana) / usize_to_f32(total);
    if kana >= MIN_KANA_COUNT || kana_ratio >= MIN_KANA_RATIO {
        Language::Ja
    } else if han >= MIN_HAN_COUNT {
        Language::Zh
    } else if let Some(Language::Ja | Language::Zh) = hint {
        hint.unwrap_or(Language::Zh)
    } else {
        Language::Latin
    }
}

fn native_char_conf_sum(line: &RecLineOutput, pred: impl Fn(char) -> bool) -> f32 {
    if line.char_confs.is_empty() {
        let count = line.text.chars().filter(|&ch| pred(ch)).count();
        return line.mean_conf * usize_to_f32(count);
    }
    line.text
        .chars()
        .zip(&line.char_confs)
        .filter(|&(ch, _)| pred(ch))
        .map(|(_, &conf)| conf)
        .sum()
}

/// Returns true for Hangul syllables and Jamo.
pub fn is_hangul(ch: char) -> bool {
    matches!(
        ch,
        '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}'
    )
}

/// Returns true for Japanese Hiragana and Katakana.
pub fn is_kana(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}'
    )
}

/// Returns true for CJK Unified Ideographs (Hanzi / Kanji / Hanja).
pub fn is_han(ch: char) -> bool {
    matches!(
        ch,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
    )
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "character counts per page are small and fit cleanly in f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}
