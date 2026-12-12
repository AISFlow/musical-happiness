//! Per-page language selection (with hint as a soft prior) and Korean+Hanja flagging.

use crate::ctc::DEFAULT_TEXT_SCORE;
use crate::layout::PageOrientation;
use crate::types::{Language, LanguageGuess, LanguageSource};

/// Soft confidence bonus given to a hinted recognizer family (never overrides strong evidence).
const HINT_CONFIDENCE_PRIOR: f32 = 0.03;

/// Minimum weighted native-script characters required for a confident visual decision.
const MIN_NATIVE_CHARS_FOR_DECISION: usize = 3;

/// Least confidence at which a recognized character is evidence of its script: the score
/// under which a whole line is dropped as unread. Glyphs a recognizer guessed below it (a
/// rotated or garbled line read as a few Hanzi) leave the page to the hint.
pub const MIN_EVIDENCE_CHAR_CONF: f32 = DEFAULT_TEXT_SCORE;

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
            counts.add(ch);
        }
        counts
    }

    /// Counts the scripts of the glyphs of `line` read with at least
    /// [`MIN_EVIDENCE_CHAR_CONF`]: only those are evidence of a script. A line without
    /// per-glyph scores counts whole when its mean reaches the bar.
    pub fn confident(line: &RecLineOutput) -> Self {
        if line.char_confs.is_empty() {
            return if line.mean_conf >= MIN_EVIDENCE_CHAR_CONF {
                Self::from_text(&line.text)
            } else {
                Self::default()
            };
        }
        let mut counts = Self::default();
        for (ch, &conf) in line.text.chars().zip(&line.char_confs) {
            if conf >= MIN_EVIDENCE_CHAR_CONF {
                counts.add(ch);
            }
        }
        counts
    }

    fn add(&mut self, ch: char) {
        if is_hangul(ch) {
            self.hangul += 1;
        } else if is_kana(ch) {
            self.kana += 1;
        } else if is_han(ch) {
            self.han += 1;
        } else if ch.is_ascii_alphanumeric() {
            self.latin_or_digit += 1;
        }
    }

    /// Total non-ASCII CJK/Kana characters.
    pub const fn cjk_total(self) -> usize {
        self.kana + self.han
    }
}

impl std::ops::Add for ScriptCounts {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            hangul: self.hangul + other.hangul,
            kana: self.kana + other.kana,
            han: self.han + other.han,
            latin_or_digit: self.latin_or_digit + other.latin_or_digit,
        }
    }
}

impl std::iter::Sum for ScriptCounts {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |total, counts| total + counts)
    }
}

/// Returns true if the probe samples contain enough confidently read native-script
/// (Hangul/Kana/Han) characters to decide script visually without a fallback pass.
pub fn has_native_script_evidence(samples: &[ProbeSample]) -> bool {
    let tally = ProbeTally::of(samples);
    tally.ko_chars.max(tally.cjk_chars) >= MIN_NATIVE_CHARS_FOR_DECISION
}

/// What the probe lines show of their script, from the glyphs read with at least
/// [`MIN_EVIDENCE_CHAR_CONF`] only: a glyph guessed under it is no evidence.
#[derive(Debug, Default)]
struct ProbeTally {
    /// Confident Hangul from `PP-OCRv5` Korean, and the sum of their scores.
    ko_chars: usize,
    ko_conf_sum: f32,
    /// Confident Kana and Han from `PP-OCRv6` small, and the sum of their scores.
    cjk_chars: usize,
    cjk_conf_sum: f32,
    /// The confident Kana and Han apart.
    kana: usize,
    han: usize,
    /// The Korean recognizer's line-score lead, summed over lines weighted by their
    /// confident native glyphs, and the sum of the weights.
    ko_lead: f32,
    weight: f32,
}

impl ProbeTally {
    fn of(samples: &[ProbeSample]) -> Self {
        let mut tally = Self::default();
        for sample in samples {
            let ko = ScriptCounts::confident(&sample.ko);
            let cjk = ScriptCounts::confident(&sample.cjk);
            tally.ko_chars += ko.hangul;
            tally.ko_conf_sum += confident_conf_sum(&sample.ko, is_hangul);
            tally.cjk_chars += cjk.cjk_total();
            tally.cjk_conf_sum += confident_conf_sum(&sample.cjk, |ch| is_kana(ch) || is_han(ch));
            tally.kana += cjk.kana;
            tally.han += cjk.han;
            let line_native = ko.hangul.max(cjk.cjk_total());
            if line_native > 0 {
                let weight = usize_to_f32(line_native);
                tally.ko_lead += (sample.ko.mean_conf - sample.cjk.mean_conf) * weight;
                tally.weight += weight;
            }
        }
        tally
    }

    fn ko_mean(&self) -> f32 {
        mean(self.ko_conf_sum, self.ko_chars)
    }

    fn cjk_mean(&self) -> f32 {
        mean(self.cjk_conf_sum, self.cjk_chars)
    }

    /// The Korean recognizer's mean line-score lead over the lines with native glyphs.
    fn pair_margin(&self) -> f32 {
        if self.weight > 0.0 {
            self.ko_lead / self.weight
        } else {
            0.0
        }
    }
}

fn mean(sum: f32, count: usize) -> f32 {
    if count > 0 {
        sum / usize_to_f32(count)
    } else {
        0.0
    }
}

/// Decides whether to recognize the page with `PP-OCRv5` Korean or `PP-OCRv6` small from
/// paired probe samples and an optional soft hint.
///
/// The hint is never trusted blindly: it adds only a small confidence prior
/// (`HINT_CONFIDENCE_PRIOR`), and decides alone only when the probe lines hold fewer than
/// three confidently read native-script characters (Latin, digits, or an unreadable page).
pub fn decide_from_probes(samples: &[ProbeSample], hint: Option<Language>) -> ProbeDecision {
    let tally = ProbeTally::of(samples);
    if tally.ko_chars.max(tally.cjk_chars) < MIN_NATIVE_CHARS_FOR_DECISION {
        return decide_when_script_ambiguous(hint, tally.kana, tally.han);
    }
    let ko_mean = tally.ko_mean();
    let cjk_mean = tally.cjk_mean();

    let hint_delta = match hint {
        Some(Language::Ko) => HINT_CONFIDENCE_PRIOR,
        Some(Language::Ja | Language::Zh | Language::Latin) => -HINT_CONFIDENCE_PRIOR,
        None => 0.0,
    };

    // Combine direct native-script character confidence with paired line confidence margin.
    let score_delta = (ko_mean - cjk_mean) * 0.5 + tally.pair_margin() * 0.5 + hint_delta;

    // A script with enough confident evidence decides outright when the other has too
    // little to be one; only when both do, the confidence margin, with the hint's prior,
    // decides.
    let ko_is_script = tally.ko_chars >= MIN_NATIVE_CHARS_FOR_DECISION;
    let cjk_is_script = tally.cjk_chars >= MIN_NATIVE_CHARS_FOR_DECISION;
    let pick_ko = match (ko_is_script, cjk_is_script) {
        (true, false) => true,
        (false, true) => false,
        _ => score_delta >= 0.0,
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
        let code = classify_cjk_script(tally.kana, tally.han, hint);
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

/// The decision for a language given by the caller and used as is (offline evaluation's
/// oracle).
pub const fn forced_decision(code: Language) -> ProbeDecision {
    let family = match code {
        Language::Ko => RecognizerFamily::Korean,
        Language::Ja | Language::Zh | Language::Latin => RecognizerFamily::CjkLatin,
    };
    ProbeDecision {
        family,
        guess: LanguageGuess {
            code,
            confidence: 1.0,
            source: LanguageSource::Forced,
        },
    }
}

/// Refines the page-level [`LanguageGuess`] from `counts`, the scripts of the glyphs the
/// page's answer holds that were read with at least [`MIN_EVIDENCE_CHAR_CONF`]
/// ([`ScriptCounts::confident`] summed over its lines).
pub fn finalize_language(
    probe: &ProbeDecision,
    counts: ScriptCounts,
    orientation: PageOrientation,
    hint: Option<Language>,
) -> LanguageGuess {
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
                match hint {
                    // As a Korean hint on the Korean side: a page that shows no script of
                    // its own keeps the language its caller named.
                    Some(code @ (Language::Ja | Language::Zh)) => LanguageGuess {
                        code,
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

/// The summed scores of the glyphs of `line` that `pred` accepts and that were read with
/// at least [`MIN_EVIDENCE_CHAR_CONF`].
fn confident_conf_sum(line: &RecLineOutput, pred: impl Fn(char) -> bool) -> f32 {
    if line.char_confs.is_empty() {
        if line.mean_conf < MIN_EVIDENCE_CHAR_CONF {
            return 0.0;
        }
        let count = line.text.chars().filter(|&ch| pred(ch)).count();
        return line.mean_conf * usize_to_f32(count);
    }
    line.text
        .chars()
        .zip(&line.char_confs)
        .filter(|&(ch, &conf)| conf >= MIN_EVIDENCE_CHAR_CONF && pred(ch))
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
