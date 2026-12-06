//! The text of a page as it is kept: in NFC, without what readers leave in it that is
//! not text, with its lines and paragraphs, and cut to a limit.

use unicode_normalization::UnicodeNormalization as _;

/// The text of a page, cleaned, and whether the limit cut it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cleaned {
    pub(crate) text: String,
    pub(crate) cut: bool,
}

/// What a character of a reader's text becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Kept as it is.
    Text(char),
    /// A space between words: runs of them are one, and none is kept at a line's ends.
    Space,
    /// The end of a line: two or more are a blank line, which parts paragraphs.
    Newline,
    /// Left out.
    Dropped,
}

/// What separates the text written so far from the next character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    None,
    Space,
    Line,
    Paragraph,
}

impl Gap {
    fn text(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Space => " ",
            Self::Line => "\n",
            Self::Paragraph => "\n\n",
        }
    }
}

/// Cleans `raw`, a reader's text of a page, and keeps at most `limit` bytes of it:
///
/// * the Latin ligatures of Unicode (`ﬁ`, `ﬂ`, …) become their letters, so that the
///   words they are in are found as typed;
/// * control characters, the replacement character (a glyph the reader could not
///   map), the byte-order mark and soft hyphens are left out;
/// * spaces of every width are one space, and none is kept at the ends of a line;
///   three or more line ends are one blank line;
/// * the result is in NFC, and is cut before the character that would take it past
///   `limit`, with no space or line end at the cut.
///
/// What is left out goes before the text is normalized, so that nothing left out can
/// stand between a letter and its marks; the limit holds on the normalized text, which
/// may be longer than what it came from.
pub(crate) fn clean(raw: &str, limit: usize) -> Cleaned {
    let mut text = String::with_capacity(raw.len().min(limit));
    for character in kept(raw).nfc() {
        if text.len() + character.len_utf8() > limit {
            // A separator comes only before text: none ends a page that is cut.
            text.truncate(text.trim_end_matches([' ', '\n']).len());
            return Cleaned { text, cut: true };
        }
        text.push(character);
    }
    Cleaned { text, cut: false }
}

/// The characters of `raw` that are kept, with a space, a line end or a blank line
/// between them where `raw` has any, and none before the first.
fn kept(raw: &str) -> impl Iterator<Item = char> + '_ {
    let mut gap = Gap::None;
    let mut started = false;
    raw.chars()
        .flat_map(expand_ligature)
        .flat_map(move |character| {
            let mut kept = None;
            match kind(character) {
                Kind::Dropped => {}
                Kind::Space => {
                    if gap == Gap::None && started {
                        gap = Gap::Space;
                    }
                }
                Kind::Newline => {
                    gap = match gap {
                        _ if !started => Gap::None,
                        Gap::None | Gap::Space => Gap::Line,
                        Gap::Line | Gap::Paragraph => Gap::Paragraph,
                    };
                }
                Kind::Text(character) => kept = Some(character),
            }
            let separator = if kept.is_some() { gap.text() } else { "" };
            if kept.is_some() {
                gap = Gap::None;
                started = true;
            }
            separator.chars().chain(kept)
        })
}

/// The letters of a Latin ligature, or the character itself.
fn expand_ligature(character: char) -> LigatureLetters {
    let letters: &'static str = match character {
        '\u{FB00}' => "ff",
        '\u{FB01}' => "fi",
        '\u{FB02}' => "fl",
        '\u{FB03}' => "ffi",
        '\u{FB04}' => "ffl",
        '\u{FB05}' | '\u{FB06}' => "st",
        other => return LigatureLetters::One(Some(other)),
    };
    LigatureLetters::Many(letters.chars())
}

/// The characters [`expand_ligature`] gives for one.
#[derive(Debug, Clone)]
enum LigatureLetters {
    One(Option<char>),
    Many(std::str::Chars<'static>),
}

impl Iterator for LigatureLetters {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::One(character) => character.take(),
            Self::Many(letters) => letters.next(),
        }
    }
}

/// What `character` becomes in the text kept.
fn kind(character: char) -> Kind {
    match character {
        // Not `\r`: the reader writes `\n` for its line ends, and a `\r` in its text is a
        // glyph a font maps to U+000D by identity (γ in TeX's math fonts), left out.
        '\n' | '\u{000B}' | '\u{000C}' | '\u{2028}' | '\u{2029}' => Kind::Newline,
        ' '
        | '\t'
        | '\u{00A0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200A}'
        | '\u{202F}'
        | '\u{205F}'
        | '\u{3000}' => Kind::Space,
        '\u{FFFD}' | '\u{FEFF}' | '\u{00AD}' => Kind::Dropped,
        other if other.is_control() => Kind::Dropped,
        other => Kind::Text(other),
    }
}

/// The longest start of `text` of at most `limit` bytes that ends on a character's
/// boundary.
pub(crate) fn cut_at_boundary(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use unicode_normalization::is_nfc;

    use super::*;

    fn cleaned(raw: &str) -> String {
        clean(raw, usize::MAX).text
    }

    #[test]
    fn decomposed_hangul_and_accents_come_out_composed() {
        // macOS writes Hangul as jamo (NFD); a ToUnicode map may too.
        let nfd = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF} cafe\u{0301}";
        assert_eq!(cleaned(nfd), "한글 café");
    }

    #[test]
    fn ligatures_become_letters_and_noise_is_left_out() {
        let raw =
            "\u{FEFF}the \u{FB01}ne-tuned \u{FB02}ow\u{FFFD} of repre\u{00AD}sentation\u{0007}";
        assert_eq!(cleaned(raw), "the fine-tuned flow of representation");
    }

    #[test]
    fn spaces_and_lines_are_kept_as_lines_and_paragraphs() {
        let raw = "  Abstract  \n\n\n  We  introduce\u{00A0}\u{3000}BERT. \r\n next line\n";
        assert_eq!(cleaned(raw), "Abstract\n\nWe introduce BERT.\nnext line");
        // A glyph mapped to `\r` (arXiv 2106.11342, page 585: γ) is left out, not a line end.
        let raw = "for some parameter \r > 0. Keeping";
        assert_eq!(cleaned(raw), "for some parameter > 0. Keeping");
    }

    #[test]
    fn a_cut_ends_on_a_whole_character_and_stays_in_nfc() {
        let raw = "가나다라마";
        for limit in 0..=raw.len() + 1 {
            let Cleaned { text, cut } = clean(raw, limit);
            assert!(text.len() <= limit, "{limit}: {text:?}");
            assert_eq!(cut, limit < raw.len(), "{limit}");
            assert!(raw.starts_with(&text), "{limit}: {text:?}");
        }
        let marks = "a\u{0328}\u{FFFD}\u{0301}e\u{00AD}\u{0301}\u{0327} q\u{0307}\u{0323}";
        for limit in 0..=marks.len() + 4 {
            let text = clean(marks, limit).text;
            assert!(is_nfc(&text), "{limit}: {text:?}");
        }
        // A cut inside a letter and its marks keeps the letter as it was composed.
        assert_eq!(
            clean("a\u{0328}\u{0301}b", 3),
            Cleaned {
                text: "\u{0105}".to_owned(),
                cut: true
            }
        );
    }

    #[test]
    fn what_is_left_out_leaves_a_letter_and_its_marks_composed() {
        // A glyph the reader could not map, or a soft hyphen, between a letter and its
        // accent: left out first, the two compose.
        assert_eq!(cleaned("e\u{FFFD}\u{0301}"), "\u{00E9}");
        assert_eq!(cleaned("e\u{00AD}\u{0301}"), "\u{00E9}");
        assert_eq!(cleaned("\u{1112}\u{FEFF}\u{1161}\u{11AB}"), "한");
    }

    #[test]
    fn the_limit_holds_on_the_normalized_text() {
        // DEVANAGARI QA is three bytes, and in NFC two characters of six.
        assert_eq!(
            clean("\u{0958}", 3),
            Cleaned {
                text: "\u{0915}".to_owned(),
                cut: true
            }
        );
        assert_eq!(
            clean("\u{0958}", 6),
            Cleaned {
                text: "\u{0915}\u{093C}".to_owned(),
                cut: false
            }
        );
    }

    #[test]
    fn a_separator_counts_toward_the_limit() {
        assert_eq!(
            clean("ab cd", 3),
            Cleaned {
                text: "ab".to_owned(),
                cut: true
            }
        );
        assert_eq!(
            clean("ab\n\ncd", 4),
            Cleaned {
                text: "ab".to_owned(),
                cut: true
            }
        );
    }

    #[test]
    fn every_short_string_of_marks_jamo_and_what_is_left_out_comes_out_in_nfc() {
        // Letters and marks that compose or reorder, jamo, and what `clean` leaves out
        // or folds (a soft hyphen, a BOM, a control, U+FFFD, spaces): every string of
        // up to four of them, cut at every limit, is in NFC.
        let alphabet = [
            'e', '\u{0301}', '\u{0327}', '\u{093C}', '\u{05B4}', '\u{1112}', '\u{1161}',
            '\u{11AB}', '\u{00AD}', '\u{FEFF}', '\u{0007}', '\u{FFFD}', ' ', '\n',
        ];
        let size = alphabet.len();
        let mut text = String::new();
        for length in 1..=4_u32 {
            for mut index in 0..size.pow(length) {
                text.clear();
                for _ in 0..length {
                    text.push(alphabet[index % size]);
                    index /= size;
                }
                for limit in 0..=text.len() + 1 {
                    let out = clean(&text, limit).text;
                    assert!(is_nfc(&out), "{text:?} at {limit}: {out:?}");
                    assert!(out.len() <= limit, "{text:?} at {limit}: {out:?}");
                }
            }
        }
    }

    #[test]
    fn a_boundary_cut_never_splits_a_character() {
        assert_eq!(cut_at_boundary("한글", 4), "한");
        assert_eq!(cut_at_boundary("한글", 6), "한글");
        assert_eq!(cut_at_boundary("abc", 99), "abc");
    }
}
