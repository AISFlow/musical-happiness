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

use fvoci_analyzer::{analyze, analyze_query, count_steps_during};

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

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ASKED.with(|asked| asked.set(asked.get().saturating_add(layout.size())));
        // SAFETY: the caller keeps the contract of `alloc_zeroed` for this layout.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ASKED.with(|asked| asked.set(asked.get().saturating_add(new_size)));
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.realloc(pointer, layout, new_size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Measures `(allocated_bytes, work_steps)` on this thread while `run` runs.
fn work_during<T>(run: impl FnOnce() -> T) -> (usize, u64) {
    let before = ASKED.with(Cell::get);
    let (steps, out) = count_steps_during(run);
    drop(black_box(out));
    (ASKED.with(Cell::get) - before, steps)
}

/// How many times the work of the text of eight times the pieces may be that of the
/// shorter. A linear analysis asks for eight times the bytes and steps (less, for what it
/// does once whatever the length), and its growing buffers too, since eight is a power of
/// two; a square asks for sixty-four.
const MOST_GROWTH: usize = 16;

/// Shorter query length below `MAX_QUERY_CHARS` (`1_024`) so `8 * QUERY_SHORT <= 1_024`
/// exercises `Query::new` and `Query::tsquery` across an 8x input growth without clipping.
const QUERY_SHORT: usize = 64;

/// What an analysis that went back over the rest of the text at every character would
/// ask for: the square of the text, which the count must tell from a line.
fn copies_every_rest(text: &str) {
    for (at, _) in text.char_indices() {
        black_box(text[at..].to_owned());
    }
}

/// Non-allocating quadratic loop: proves a step counter catches O(n^2) CPU work that
/// allocates zero bytes.
fn scans_every_pair(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut steps = 0_u64;
    for i in 0..bytes.len() {
        for j in i..bytes.len() {
            black_box(bytes[i] ^ bytes[j]);
            steps += 1;
        }
    }
    steps
}

#[test]
fn the_work_of_a_long_hostile_text_grows_with_its_length() {
    fvoci_analyzer::load();
    let (short, long) = ("a".repeat(SHORT), "a".repeat(8 * SHORT));
    let ((short_square, _), (long_square, _)) = (
        work_during(|| copies_every_rest(&short)),
        work_during(|| copies_every_rest(&long)),
    );
    assert!(
        long_square > MOST_GROWTH * short_square,
        "the byte count tells a square from a line: {short_square} B, then {long_square} B"
    );
    let (short_noalloc_bytes, _) = work_during(|| scans_every_pair(&short[..128]));
    assert_eq!(short_noalloc_bytes, 0, "control loop allocates zero bytes");
    let (short_noalloc_steps, long_noalloc_steps) = (
        scans_every_pair(&short[..128]),
        scans_every_pair(&long[..1024]),
    );
    assert!(
        long_noalloc_steps > u64::try_from(MOST_GROWTH).expect("fits") * short_noalloc_steps,
        "step counter distinguishes non-allocating quadratic work"
    );

    let max_step_growth = u64::try_from(MOST_GROWTH).expect("fits");
    for (name, make) in HOSTILE {
        let (short, long) = (make(SHORT), make(8 * SHORT));
        let index = [
            work_during(|| analyze(&short)),
            work_during(|| analyze(&long)),
        ];
        let query_cut = [
            work_during(|| analyze_query(&short)),
            work_during(|| analyze_query(&long)),
        ];
        // Query-only work below the 1,024-char cap (exercises Query::new + tsquery).
        let (q_short, q_long) = (make(QUERY_SHORT), make(8 * QUERY_SHORT));
        let query_full = [
            work_during(|| analyze_query(&q_short).map(|q| q.tsquery())),
            work_during(|| analyze_query(&q_long).map(|q| q.tsquery())),
        ];
        for (kind, [(short_bytes, short_steps), (long_bytes, long_steps)]) in [
            ("for the index", index),
            ("as a bounded query", query_cut),
            ("as an unclipped query+tsquery", query_full),
        ] {
            assert!(
                long_bytes <= MOST_GROWTH * short_bytes.max(1),
                "{name}, {kind}: {short_bytes} B -> {long_bytes} B"
            );
            assert!(
                short_steps > 0,
                "{name}, {kind}: work steps must be non-zero"
            );
            assert!(
                long_steps <= max_step_growth * short_steps,
                "{name}, {kind}: {short_steps} steps -> {long_steps} steps"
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

/// A query is cut before it is made uniform (#220, R2 P3): a pasted megabyte asks for no
/// more work and memory than a few thousand characters of the same text do, whatever
/// its text.
#[test]
fn a_pasted_megabyte_costs_what_its_first_thousands_of_characters_cost() {
    fvoci_analyzer::load();
    for (name, make) in HOSTILE {
        let (bounded, pasted) = (make(4_096), make(64 * 1_024));
        let (bounded_bytes, bounded_steps) = work_during(|| analyze_query(&bounded));
        let (pasted_bytes, pasted_steps) = work_during(|| analyze_query(&pasted));
        assert!(
            pasted_steps <= 2 * bounded_steps.max(1) && pasted_bytes <= 2 * bounded_bytes.max(1),
            "{name}: {bounded_steps} steps and {bounded_bytes} B at the bound, \
             {pasted_steps} steps and {pasted_bytes} B for {} bytes pasted",
            pasted.len()
        );
    }
}
