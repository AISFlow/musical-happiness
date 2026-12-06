//! Input that tries to break the analysis: any text at all, and long runs that would
//! cost the square of their length in an analysis that went back over them. That cost
//! is counted, not timed, so that what else the machine does cannot fail a test: the
//! time is a measurement of its own, run by name in a release build,
//!
//! ```text
//! cargo test --release -p fvoci-analyzer --test analysis -- --ignored --nocapture the_time_of
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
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

/// A kind of hostile text, and how to make `n` of its repeated pieces.
type Hostile = (&'static str, fn(usize) -> String);

/// The long runs, each made of `SHORT` pieces and of eight times as many.
const HOSTILE: [Hostile; 8] = [
    ("one syllable", |n| "가".repeat(n)),
    ("one syllable, spaced", |n| "가 ".repeat(n)),
    ("combining marks", |n| format!("a{}", "\u{0301}".repeat(n))),
    ("Hangul and marks", |n| "가\u{0301}".repeat(n)),
    ("mixed scripts", |n| "가a1東ж.".repeat(n)),
    ("camel case", |n| "aB".repeat(n)),
    ("jamo", |n| "\u{1100}".repeat(n)),
    ("marks that hold words", |n| "a.".repeat(n)),
];

/// How many pieces the shorter text of each kind has.
const SHORT: usize = 1_500;

/// The allocator of this test binary: the system's, which counts the bytes each thread
/// asks of it, so that the work of an analysis is read as a number, the same on every
/// run and whatever runs beside it ([`asked_during`]).
struct Counting;

thread_local! {
    /// The bytes this thread has asked for: every block, and every block a growth
    /// moves to (`realloc` is the trait's own, which asks `alloc` for it).
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call is handed on to the system's allocator with the arguments it was
// given; the counter beside it holds no memory and asks for none.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ASKED.with(|asked| asked.set(asked.get().saturating_add(layout.size())));
        // SAFETY: the caller keeps the contract of `alloc` for this layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The bytes this thread asks to allocate while `run` runs: its work, counted. Nearly
/// every step of the analysis makes something as it goes (the text made uniform, the
/// lattice of each span of Korean, every token and lexeme), so the count grows as the
/// work does. A pass that went back over the text and made nothing is not counted:
/// that is what the measurement of time is for.
fn asked_during<T>(run: impl FnOnce() -> T) -> usize {
    let before = ASKED.with(Cell::get);
    drop(black_box(run()));
    ASKED.with(Cell::get) - before
}

/// How many times the work of the text of eight times the pieces may be that of the
/// shorter. A linear analysis asks for eight times the bytes (less, for what it asks
/// once whatever the length), and its growing buffers too, since eight is a power of
/// two; a square asks for sixty-four.
const MOST_GROWTH: usize = 16;

/// What an analysis that went back over the rest of the text at every character would
/// ask for: the square of the text, which the count must tell from a line.
fn copies_every_rest(text: &str) {
    for (at, _) in text.char_indices() {
        black_box(text[at..].to_owned());
    }
}

#[test]
fn the_work_of_a_long_hostile_text_grows_with_its_length() {
    fvoci_analyzer::load();
    let (short, long) = ("a".repeat(SHORT), "a".repeat(8 * SHORT));
    let (short_square, long_square) = (
        asked_during(|| copies_every_rest(&short)),
        asked_during(|| copies_every_rest(&long)),
    );
    assert!(
        long_square > MOST_GROWTH * short_square,
        "the count tells a square from a line: {short_square} B, then {long_square} B"
    );
    for (name, make) in HOSTILE {
        let (short, long) = (make(SHORT), make(8 * SHORT));
        let index = [
            asked_during(|| analyze(&short)),
            asked_during(|| analyze(&long)),
        ];
        let query = [
            asked_during(|| analyze_query(&short)),
            asked_during(|| analyze_query(&long)),
        ];
        for (kind, [short_work, long_work]) in [("for the index", index), ("as a query", query)] {
            assert!(
                long_work <= MOST_GROWTH * short_work,
                "{name}, {kind}: {short_work} B for {SHORT} pieces, {long_work} B for \
                 eight times as many"
            );
        }
    }
}

/// The least time of three runs of `run`.
fn least_time<T>(run: impl Fn() -> T) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            black_box(run());
            start.elapsed()
        })
        .min()
        .expect("three times")
}

#[test]
#[ignore = "a measurement of time, run by name in a release build"]
fn the_time_of_a_long_hostile_text() {
    fvoci_analyzer::load();
    println!("| text | {SHORT} pieces | eight times as many | ratio |");
    println!("|---|---|---|---|");
    for (name, make) in HOSTILE {
        let (short, long) = (make(SHORT), make(8 * SHORT));
        let time = |text: &str| least_time(|| (analyze(text), analyze_query(text)));
        let (short_time, long_time) = (time(&short), time(&long));
        println!(
            "| {name} | {short_time:?} | {long_time:?} | {:.1} |",
            long_time.as_secs_f64() / short_time.as_secs_f64()
        );
    }
}
