//! Input that tries to break the analysis: any text at all, and long runs that would
//! take the time of their square in an analysis that went back over them.

use std::time::{Duration, Instant};

use fvoci_analyzer::{analyze, analyze_query};

use super::{finds, tsquery};

/// The `SplitMix64` generator: numbers from a seed, the same on every run, so that a
/// failing text can be made again from its seed.
pub(super) struct Random(pub(super) u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number below `bound`, which is not zero.
    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("a bound fits");
        usize::try_from(self.next() % bound).expect("below the bound")
    }
}

/// Pieces of text: Hangul as written and decomposed, its letters alone, other scripts,
/// marks that combine, join or turn the direction, signs outside the basic plane, and
/// the marks that hold words together.
const PIECES: [&str; 32] = [
    "보고서",
    "를",
    "작성",
    "했습니다",
    "가",
    " ",
    "\t",
    "\n",
    "\u{3000}",
    "ㅋ",
    "\u{1100}\u{1161}\u{11A8}",
    "\u{0301}",
    "\u{034F}",
    "\u{200D}",
    "\u{202E}",
    "\u{FEFF}",
    "😀",
    "👩‍👩‍👧",
    "𝒳",
    "e\u{0301}",
    "İ",
    "ß",
    "東京",
    "カタカナ",
    "مرحبا",
    "हिन्दी",
    "getUserName",
    "v1.2.3",
    "10.1000/xyz",
    "_",
    "'\\\"",
    "Ｆｕｌｌ",
];

/// A text of pieces at random, up to `most` of them.
pub(super) fn text(random: &mut Random, most: usize) -> String {
    let count = random.below(most + 1);
    (0..count)
        .map(|_| PIECES[random.below(PIECES.len())])
        .collect()
}

/// The word between the two layouts of a token, and before each noun the next reading
/// adds, in the lexemes of a text (see `Lexemes`), which no query asks for.
const GAP: &str = "-0";

/// Whether `lexeme` is one: lowercase letters and digits, at least one, at most 64.
fn is_lexeme(lexeme: &str) -> bool {
    let count = lexeme.chars().count();
    (1..=64).contains(&count)
        && lexeme
            .chars()
            .all(|c| c.is_alphabetic() || c.is_ascii_digit())
        && lexeme.to_lowercase() == lexeme
}

#[test]
fn any_text_is_analyzed_into_lexemes_and_its_own_query_finds_it() {
    let mut random = Random(25);
    for round in 0..2_000 {
        let text = text(&mut random, 24);
        let analysis = analyze(&text);
        for lexemes in [&analysis.best, &analysis.added] {
            if !lexemes.is_empty() {
                for lexeme in lexemes.as_str().split(' ') {
                    assert!(
                        lexeme == GAP || is_lexeme(lexeme),
                        "round {round}: {lexeme:?} of {text:?}"
                    );
                }
            }
        }
        let Some(query) = tsquery(&text) else {
            continue;
        };
        assert!(!query.contains('\\'), "round {round}: {query} of {text:?}");
        for lexeme in query.split('\'').skip(1).step_by(2) {
            assert!(
                is_lexeme(lexeme),
                "round {round}: {lexeme:?} in {query} of {text:?}"
            );
        }
        assert!(finds(&text, &text), "round {round}: {query} finds {text:?}");
    }
}

#[test]
fn nothing_to_search_for_is_no_query() {
    for text in ["", "   ", "...", "😀😀", "\u{0301}\u{0301}", "-_-", "ㅋㅋ"] {
        assert_eq!(analyze_query(text), None, "{text:?}");
    }
}

/// The least time of three analyses of `text`, for the index and as a query.
fn time_of(text: &str) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(analyze(text));
            std::hint::black_box(analyze_query(text));
            start.elapsed()
        })
        .min()
        .expect("three times")
}

/// A kind of hostile text, and how to make `n` of its repeated pieces.
type Hostile = (&'static str, fn(usize) -> String);

#[test]
fn the_time_of_a_long_hostile_text_grows_with_its_length() {
    let unit = 1_500;
    let hostile: [Hostile; 8] = [
        ("one syllable", |n| "가".repeat(n)),
        ("one syllable, spaced", |n| "가 ".repeat(n)),
        ("combining marks", |n| format!("a{}", "\u{0301}".repeat(n))),
        ("Hangul and marks", |n| "가\u{0301}".repeat(n)),
        ("mixed scripts", |n| "가a1東ж.".repeat(n)),
        ("camel case", |n| "aB".repeat(n)),
        ("jamo", |n| "\u{1100}".repeat(n)),
        ("marks that hold words", |n| "a.".repeat(n)),
    ];
    fvoci_analyzer::load();
    for (name, make) in hostile {
        let short = time_of(&make(unit));
        let long = time_of(&make(8 * unit));
        // Eight times the text: about eight times the time, where a square would take
        // sixty-four. A slow or busy machine slows both alike.
        let ratio = long.as_secs_f64() / short.as_secs_f64().max(1e-6);
        assert!(
            ratio < 24.0,
            "{name}: {short:?} for {unit}, {long:?} for eight times"
        );
    }
}
