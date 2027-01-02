//! The scripts of a text: which one a character is of, and how many of each a line holds.

use super::{MIN_EVIDENCE_CHAR_CONF, RecLineOutput};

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
