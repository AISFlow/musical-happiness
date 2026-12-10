//! Text as the lexemes of PostgreSQL's full-text search: Korean by its morphemes, any
//! other script by its letters and digits, the same for what is stored and what is
//! asked for.
//!
//! [`analyze`] makes the lexemes of a text for the index, an [`Analysis`] of two parts
//! that are given to `to_tsvector('simple', …)` and weighted apart. [`analyze_query`]
//! makes the [`Query`] of what was typed, whose [`Query::tsquery`] is bound as
//! `$1::tsquery`. The `simple` configuration only lowercases, and every
//! lexeme is lowercase letters and digits already, which PostgreSQL's parser reads as
//! one word: what the index holds is what this crate wrote, and the query asks for it
//! in the same terms. A letter is one by the Unicode tables of the toolchain; a letter
//! newer than the database's tables (one of Unicode 18 on a glibc of Unicode 16) is no
//! letter to its parser, which splits the lexeme there, and a query for it finds
//! nothing.
//!
//! # What a text becomes
//!
//! - Unicode's composed form (NFC), with the full-width and half-width forms and the
//!   ideographic space taken first as what they stand for, and the decimal digits of
//!   every script as ASCII digits: a decomposed `한글` is `한글`, `ＡＢＣ` is `ABC`,
//!   `ｶﾞ` is `ガ`, `٢٠٢٦` is `2026`.
//! - Hangul: its morphemes (see the `korean` module). Particles and endings go; a
//!   conjugated form gives its stem, a compound noun its parts and itself.
//!   `보고서를 작성했습니다` asks for `보고 서 보고서 작성`. The index holds besides,
//!   apart and ranked lower ([`Analysis::added`]), the nouns of two syllables or more
//!   that the next best reading has and the best has not, so that a text the dictionary
//!   reads otherwise than a query is still found by its nouns (`협력` finds `협력사`). On
//!   a labelled set of 48 texts and 102 queries that finds 97.9% of the relevant
//!   matches at a precision of 97.9%; the best reading alone finds 93.6% (97.8%), and
//!   all of the next reading 100% at 81.0%.
//! - Other scripts: words between marks, split where the case or the kind of character
//!   changes, a word of more than one part kept whole too (see the `words` module).
//!   `getUserName` is `get user name`, then `getusername`; `v1.2.3` is `v 1 2 3`, then
//!   `v1 2 3`. Between the two stands a word that is no lexeme (`-0`), so that a phrase
//!   asked for runs within one of them and never from the one into the other (see the
//!   `token` module).
//!
//! A query is the same analysis, each token of it a term that a text must match: its
//! parts next to each other (`<->`), or its word whole. So `보고서작성` and `보고서 작성`
//! find each other, and `1.2.3` finds `v1.2.3`.
//!
//! # Versions
//!
//! What a text analyzes to is fixed by [`ANALYZER_VERSION`]. Every stored `tsvector`
//! records the version that made it, and a search asks with the lexemes of the same
//! version as the index it searches: lexemes of two versions are not compared. The
//! version is raised with every change that changes what any text analyzes to: the
//! rules of this crate, the dictionary, the version of lindera, and the Unicode tables
//! of three sources: the toolchain's (`char`: which letters there are, their case and
//! their lowercase), `unicode-normalization`'s (composition, and the forms taken as
//! what they stand for) and the data of `icu_properties` (which characters are
//! ideographs, of which script, and which are decimal digits). A test holds the
//! version of Unicode each reports to the one the analysis was made with, so that a
//! toolchain or a crate that brings other tables fails until the version is decided.
//! When it is raised, the stored vectors are made again.
//!
//! # Cost
//!
//! The dictionary is compiled into the crate, compressed (about 20 MB). It is read
//! once, on the first analysis or at [`load`], into about 85 MB of memory (a quarter
//! of a second); after that the analysis reads no file, socket or clock and waits for
//! nothing, and its time and memory grow in proportion to the text. It is work for a
//! processor, as slow as 0.1 MiB a second for the worst Korean on a busy machine: the
//! store analyzes a text before it opens the transaction that writes it, on a thread
//! for blocking work (`spawn_blocking`).
//!
//! # Long texts
//!
//! PostgreSQL keeps the positions of a `tsvector` below 16,384 (and 256 of one lexeme),
//! and refuses one of 1 MiB. Past the last position a term that only its parts next to
//! each other match (`README.md`, `v9.8.7`) is found no more, though a lexeme alone
//! still is. A word of more than one part, or a compound of which one part is kept,
//! takes a position for each part, one for the gap and one for each word joined, so
//! the positions run out at about 13 KiB of version numbers, 20 KiB of identifiers in
//! camelCase, 33 KiB of file paths, 48 KiB of unspaced Korean, and 80–100 KiB of
//! English or Korean prose; the lexemes reach 1 MiB from about 370 KiB of the densest
//! of these. What is stored keeps within that: the store cuts or divides a long text by
//! these numbers before it analyzes it. A query asks for at most the first 1,024
//! characters of what was typed ([`Query::is_cut`]).
//!
//! # Licences
//!
//! The crate is under the MIT licence, the dictionary's data under the Apache License
//! 2.0, whose notice (`dictionary/NOTICE.txt`) goes with every binary that holds it:
//! the server's `about.hbs` carries it, as it carries Zstandard's, from when the server
//! names this crate.

mod dictionary;
mod korean;
mod lexeme;
mod query;
mod text;
mod token;
mod words;

use std::collections::HashSet;
use std::sync::LazyLock;

use lexeme::Lexeme;
pub use lexeme::{Analysis, Lexemes};
use query::Clause;
pub use query::{Query, RANK_LEXEMES};
use text::Run;
use token::Token;

/// The version of the analysis: see the crate's documentation. Stored beside every
/// `tsvector` made from [`analyze`] (an `integer` column).
pub const ANALYZER_VERSION: i32 = 1;

/// The version of Unicode whose tables [`ANALYZER_VERSION`] was made with, as each
/// source of them reports it (the crate's documentation, "Versions"): the toolchain
/// (`char::UNICODE_VERSION`), `unicode-normalization` (its `UNICODE_VERSION`) and the
/// data of `icu_properties` (`icu_properties_data::unicode_tag!`). A test holds them:
/// when one changes, decide the version (raise it, or show that no text analyzes to
/// anything else), then set the new one here.
#[cfg(test)]
const UNICODE_VERSIONS: [(&str, &str); 3] = [
    ("the toolchain", "18.0.0"),
    ("unicode-normalization", "18.0.0"),
    ("icu_properties", "18.0.0"),
];

/// Reads the dictionary now rather than on the first analysis, which would wait for it
/// (a few hundred milliseconds). A server calls it as it starts.
///
/// # Panics
///
/// Never: the dictionary is compiled into the crate, and its tests read it.
pub fn load() {
    LazyLock::force(&dictionary::SEGMENTER);
}

/// The lexemes of `text` for the index: those of its best reading, and the nouns the
/// next reading adds, which a search ranks lower ([`Analysis`]): each once, and none
/// that the best reading has anywhere in the text.
///
/// # Panics
///
/// Never: see [`load`].
pub fn analyze(text: &str) -> Analysis {
    let mut added = Vec::new();
    let tokens = tokens(&text::normalize(text), &mut added);
    let mut analysis = Analysis::default();
    for token in &tokens {
        token.write(&mut analysis.best);
    }
    let mut seen: HashSet<&Lexeme> = tokens.iter().flat_map(Token::lexemes).collect();
    for lexeme in &added {
        if seen.insert(lexeme) {
            analysis.added.push_apart(lexeme);
        }
    }
    analysis
}

/// The query of what was typed, `text`; `None` if the analysis leaves no lexeme of it:
/// it has no letter or decimal digit of a script other than Hangul, and of its Korean
/// the dictionary keeps no morpheme (`ㅋㅋㅋ`, `그리고`). Marks, symbols, emoji and
/// spaces are never searched for. Particles and endings on a word go, but one typed
/// alone may be read as a word (`을를이가` asks for `을` and `이가`). What was typed is
/// cut before it is made uniform, so that a paste of any length costs as much as one
/// of a few thousand characters.
///
/// # Panics
///
/// Never: see [`load`].
pub fn analyze_query(text: &str) -> Option<Query> {
    // Cut first, then made uniform: what is past the bound costs nothing.
    let (typed, typed_cut) = query::typed_within_bound(text);
    let text = text::normalize(typed);
    let (within, cut) = query::within_bound(&text);
    let cut = if typed_cut == query::Typed::Cut {
        typed_cut
    } else {
        cut
    };
    Query::of_clauses(clauses(within), cut)
}

/// Counts `n` non-allocating work steps for linearity tests when `test-util` is enabled;
/// compiles to nothing in production builds.
#[inline]
pub(crate) fn count_steps(n: usize) {
    #[cfg(feature = "test-util")]
    steps::add(n);
    #[cfg(not(feature = "test-util"))]
    let _ = n;
}

#[cfg(feature = "test-util")]
mod steps {
    use std::cell::Cell;

    thread_local! {
        static STEPS: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn add(n: usize) {
        let delta = u64::try_from(n).unwrap_or(u64::MAX);
        STEPS.with(|steps| steps.set(steps.get().saturating_add(delta)));
    }

    pub(super) fn read() -> u64 {
        STEPS.with(Cell::get)
    }
}

/// Returns `(steps, result)` measuring work units on this thread during `run`
/// (including non-allocating loops and query-only work).
#[cfg(feature = "test-util")]
pub fn count_steps_during<T>(run: impl FnOnce() -> T) -> (u64, T) {
    let before = steps::read();
    let out = run();
    (steps::read().saturating_sub(before), out)
}

/// The tokens of `text`, made uniform ([`text::normalize`]), in order, Korean of its
/// best reading, and the nouns the next reading adds to it (`added`): for the index.
fn tokens(text: &str, added: &mut Vec<Lexeme>) -> Vec<Token> {
    let mut tokens = Vec::new();
    for run in text::runs(text) {
        match run {
            Run::Korean { span, after } => {
                korean::tokens(span, after, &mut tokens, Some(&mut *added));
            }
            Run::Other(run) => tokens.extend(words::token(run)),
        }
    }
    tokens
}

/// The clauses a query asks for of `text`, made uniform, in order: Korean of its best
/// reading, a word at a time ([`korean::clauses`]), every other token a term.
fn clauses(text: &str) -> Vec<Clause> {
    let mut clauses = Vec::new();
    for run in text::runs(text) {
        match run {
            Run::Korean { span, after } => korean::clauses(span, after, &mut clauses),
            Run::Other(run) => clauses.extend(
                words::token(run)
                    .into_iter()
                    .flat_map(|token| Clause::of_word(vec![token], None)),
            ),
        }
    }
    clauses
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SHA-256 `lindera-ko-dic` 7.3.0 names for its dictionary in `prebuilt.json`.
    const PUBLISHED_SHA256: &str =
        "93754b27603e016207265232c92399357d7ed37315204968b8f9df40cc55b810";

    #[test]
    fn the_archive_is_the_one_lindera_published_and_its_notice_is_kept_beside_it() {
        use sha2::{Digest as _, Sha256};
        use std::fmt::Write as _;
        let digest = Sha256::digest(dictionary::ARCHIVE).iter().fold(
            String::with_capacity(64),
            |mut digest, byte| {
                write!(digest, "{byte:02x}").expect("a String takes any text");
                digest
            },
        );
        assert_eq!(
            digest, PUBLISHED_SHA256,
            "the archive as lindera published it"
        );
        let notice = dictionary::notice(dictionary::ARCHIVE).expect("the archive has a notice");
        assert_eq!(
            notice,
            include_str!("../dictionary/NOTICE.txt"),
            "dictionary/NOTICE.txt is the archive's notice"
        );
        assert!(
            notice.contains("mecab-ko-dic-2.1.1-20180720")
                && notice.contains("Apache License\n                           Version 2.0"),
            "the data is mecab-ko-dic's, under the Apache License 2.0"
        );
    }

    #[test]
    fn the_unicode_tables_are_those_the_version_was_made_with() {
        let version = |(major, minor, update): (u8, u8, u8)| format!("{major}.{minor}.{update}");
        let reported = [
            version(char::UNICODE_VERSION),
            version(unicode_normalization::UNICODE_VERSION),
            icu_properties_data::unicode_tag!().to_owned(),
        ];
        for ((source, made_with), reported) in UNICODE_VERSIONS.iter().zip(&reported) {
            assert_eq!(
                reported, made_with,
                "{source} brings the tables of another Unicode than ANALYZER_VERSION \
                 {ANALYZER_VERSION} was made with: decide the version (the crate's \
                 documentation, \"Versions\"), then set UNICODE_VERSIONS"
            );
        }
    }

    #[test]
    fn what_is_not_a_dictionary_is_refused() {
        assert!(
            matches!(
                dictionary::read(b"not an archive"),
                Err(dictionary::DictionaryError::Archive(_))
            ),
            "bytes that are no archive"
        );
    }
}
