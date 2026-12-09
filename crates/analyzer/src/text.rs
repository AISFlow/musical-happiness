//! A text made uniform, and cut into the runs each kind of analysis takes.

use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::decompose_compatible;

use crate::lexeme::is_lexeme_char;

/// The most characters of Korean analyzed at once. A longer span is cut at its last
/// space before this many, or here if it has none: a sentence is far shorter, and the
/// analysis of a span takes time and memory in proportion to it.
pub(crate) const MAX_KOREAN_SPAN: usize = 512;

/// `text` in Unicode's composed form (NFC), its full-width and half-width forms taken
/// first as the characters they stand for (`ＡＢＣ１２３` as `ABC123`, `ｶﾞ` as `ガ`, the
/// ideographic space as a space), so that a mark after one composes with what it
/// stands for (`Ｅ` and an acute as `É`), and with the decimal digits of every script
/// as ASCII digits (`٢٠٢٦` and `२०२६` as `2026`), so that a number is found however it
/// was written. A run of more than 30 combining marks is broken as Unicode's
/// stream-safe format breaks it, so that putting a run in order takes time in
/// proportion to it.
pub(crate) fn normalize(text: &str) -> String {
    let mut narrowed = String::with_capacity(text.len());
    let mut chars = 0_usize;
    for c in text.chars() {
        chars += 1;
        if is_width_form(c) {
            decompose_compatible(c, |part| narrowed.push(part));
        } else {
            narrowed.push(c);
        }
    }
    crate::count_steps(chars);
    let mut out = String::with_capacity(narrowed.len());
    let mut out_chars = 0_usize;
    for c in narrowed.chars().stream_safe().nfc() {
        out_chars += 1;
        out.push(ascii_digit(c).unwrap_or(c));
    }
    crate::count_steps(out_chars);
    out
}

/// The ASCII digit of `c` if it is a decimal digit of any script (`٢` is `2`). Unicode
/// keeps every ten decimal digits (`Nd`) contiguous and in order from zero, a policy of
/// its stability, and runs of tens that meet (the mathematical digits) count on by
/// tens; so the value of a digit is how many decimal digits come before it, modulo ten.
fn ascii_digit(c: char) -> Option<char> {
    let is_decimal = |code: u32| {
        char::from_u32(code).is_some_and(|c| {
            CodePointMapData::<GeneralCategory>::new().get(c) == GeneralCategory::DecimalNumber
        })
    };
    let code = u32::from(c);
    if c.is_ascii() || !is_decimal(code) {
        return None;
    }
    let before = (1..=code)
        .take_while(|back| is_decimal(code - back))
        .count();
    let value = u32::try_from(before % 10).expect("a remainder of ten fits in a u32");
    char::from_digit(value, 10)
}

/// Whether `c` is a full-width or half-width form of another character, which its
/// compatibility decomposition gives: the block of those forms, and the ideographic
/// space.
fn is_width_form(c: char) -> bool {
    matches!(c, '\u{3000}' | '\u{FF00}'..='\u{FFEF}')
}

/// Whether `c` is Hangul: a syllable, or a letter of the alphabet (jamo) in any of its
/// forms.
pub(crate) fn is_hangul(c: char) -> bool {
    matches!(
        c,
        '\u{AC00}'..='\u{D7A3}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{D7B0}'..='\u{D7FF}'
            | '\u{FFA0}'..='\u{FFDC}'
    )
}

/// Whether `c` holds the words of a run of other scripts together, as in a version
/// (`1.2.3`), a file (`a/b.txt`), an address (`a@b`), an identifier (`snake_case`,
/// `kebab-case`) or a DOI (`10.1000/xyz`). Any other mark ends the run, as a space does.
pub(crate) fn is_binding(c: char) -> bool {
    matches!(
        c,
        '.' | '/' | '\\' | ':' | '@' | '#' | '+' | '_' | '-' | '~' | '=' | '&' | '%'
    )
}

/// A run of a text: what one kind of analysis takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run<'text> {
    /// Korean: words of Hangul with the spaces and marks between them, analyzed together
    /// so that each word is read in its sentence. At most [`MAX_KOREAN_SPAN`]
    /// characters, without a space at either end.
    Korean {
        span: &'text str,
        /// The last character of the run of another script that the span follows
        /// without a space, whose word the span's first particle belongs to (`fvoci의`).
        after: Option<char>,
    },
    /// Letters and digits of other scripts, and what holds them together.
    Other(&'text str),
}

/// Whether `c` belongs to a run of other scripts rather than to Korean.
fn is_other(c: char) -> bool {
    !is_hangul(c) && (is_lexeme_char(c) || is_binding(c))
}

/// The runs of `text`, in order.
pub(crate) fn runs(text: &str) -> Runs<'_> {
    Runs {
        text,
        at: 0,
        last_other: None,
    }
}

/// The runs of a text, one after another: see [`runs`].
#[derive(Debug, Clone)]
pub(crate) struct Runs<'text> {
    text: &'text str,
    /// Where the next run is looked for, in bytes.
    at: usize,
    /// The last character of the run of another script that ends at `at`, if one does.
    last_other: Option<char>,
}

impl<'text> Iterator for Runs<'text> {
    type Item = Run<'text>;

    fn next(&mut self) -> Option<Run<'text>> {
        loop {
            let rest = &self.text[self.at..];
            let first = rest.chars().next()?;
            if is_other(first) {
                let end = rest.find(|c: char| !is_other(c)).unwrap_or(rest.len());
                self.at += end;
                let run = &rest[..end];
                self.last_other = run.chars().next_back();
                return Some(Run::Other(run));
            }
            let after = self.last_other.take().filter(|_| !first.is_whitespace());
            let end = korean_end(rest);
            self.at += end;
            let span = rest[..end].trim();
            if span.contains(is_hangul) {
                return Some(Run::Korean { span, after });
            }
        }
    }
}

/// Where the Korean span that `rest` begins with ends, in bytes: before the first
/// character of another script, or where [`MAX_KOREAN_SPAN`] cuts it.
fn korean_end(rest: &str) -> usize {
    let mut last_space = None;
    let mut scanned = 0_usize;
    for (count, (at, c)) in rest.char_indices().enumerate() {
        scanned += 1;
        if is_other(c) {
            crate::count_steps(scanned);
            return at;
        }
        if count == MAX_KOREAN_SPAN {
            crate::count_steps(scanned);
            return last_space.filter(|space| *space > 0).unwrap_or(at);
        }
        if c.is_whitespace() {
            last_space = Some(at);
        }
    }
    crate::count_steps(scanned);
    rest.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<Run<'_>> {
        runs(text).collect()
    }

    #[test]
    fn korean_and_other_scripts_are_runs_of_their_own() {
        let korean = |span, after| Run::Korean { span, after };
        assert_eq!(
            cut("fvoci의 v1.2.3 에서 (보고서 작성), README.md를!"),
            [
                Run::Other("fvoci"),
                korean("의", Some('i')),
                Run::Other("v1.2.3"),
                korean("에서 (보고서 작성),", None),
                Run::Other("README.md"),
                korean("를!", Some('d')),
            ]
        );
        assert_eq!(cut("  \t…  "), []);
    }

    #[test]
    fn a_long_span_of_korean_is_cut_at_a_space() {
        let words = vec!["보고서"; MAX_KOREAN_SPAN / 2].join(" ");
        let lengths: Vec<usize> = runs(&words)
            .map(|run| match run {
                Run::Korean { span, .. } => span.chars().count(),
                Run::Other(run) => panic!("not Korean: {run}"),
            })
            .collect();
        assert!(
            lengths.iter().all(|length| *length <= MAX_KOREAN_SPAN),
            "{lengths:?}"
        );
        assert_eq!(
            lengths.iter().sum::<usize>() + lengths.len() - 1,
            words.chars().count()
        );
        let unspaced = "가".repeat(MAX_KOREAN_SPAN * 2 + 1);
        let lengths: Vec<usize> = runs(&unspaced)
            .map(|run| match run {
                Run::Korean { span, .. } => span.chars().count(),
                Run::Other(run) => panic!("not Korean: {run}"),
            })
            .collect();
        assert_eq!(
            lengths,
            [MAX_KOREAN_SPAN, MAX_KOREAN_SPAN, 1],
            "cut without a space"
        );
    }

    #[test]
    fn decomposed_hangul_and_full_width_letters_are_made_uniform() {
        let decomposed: String = "한글 보고서".nfd().collect();
        assert_ne!(decomposed, "한글 보고서");
        assert_eq!(normalize(&decomposed), "한글 보고서");
        assert_eq!(normalize("ＡＢＣ１２３\u{3000}끝"), "ABC123 끝");
    }

    #[test]
    fn a_decimal_digit_of_any_script_is_its_ascii_digit() {
        assert_eq!(
            normalize("٢٠٢٦ ۲۰۲۶ २०२६ ๒๐๒๖ 𝟐𝟎𝟐𝟔"),
            "2026 2026 2026 2026 2026"
        );
        assert_eq!(
            normalize("ⅻ ½ ²"),
            "ⅻ ½ ²",
            "numbers that are no decimal digit stay"
        );
        // What the value of a digit rests on: every run of decimal digits is of tens.
        let decimal = |c: char| ascii_digit(c).is_some();
        for code in 0x80..=0x10_FFFF_u32 {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            let starts = decimal(c) && !char::from_u32(code - 1).is_some_and(decimal);
            if starts {
                assert_eq!(
                    ascii_digit(c),
                    Some('0'),
                    "U+{code:04X} begins a run at zero"
                );
                let length = (code..=u32::from(char::MAX))
                    .take_while(|&code| char::from_u32(code).is_some_and(decimal))
                    .count();
                assert_eq!(length % 10, 0, "the run from U+{code:04X} is of tens");
            }
        }
    }

    #[test]
    fn a_mark_after_a_width_form_composes_with_what_it_stands_for() {
        assert_eq!(
            normalize("\u{FF25}\u{0301}cole"),
            "École",
            "full-width E, acute"
        );
        assert_eq!(
            normalize("ｶﾞｲﾄﾞ ﾊﾟﾝ"),
            "ガイド パン",
            "half-width kana, (semi-)voiced"
        );
        assert_eq!(
            normalize("ﾍﾞ\u{0301}"),
            "ベ\u{0301}",
            "a mark that composes with nothing stays"
        );
    }

    #[test]
    fn a_long_run_of_combining_marks_is_broken() {
        let marks = format!("a{}", "\u{0301}".repeat(100));
        let normalized = normalize(&marks);
        assert!(normalized.starts_with('á'), "{normalized:?}");
        assert!(
            normalized.contains('\u{034F}'),
            "a grapheme joiner breaks the run"
        );
    }
}
