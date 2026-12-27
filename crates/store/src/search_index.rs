//! The index of the workspace search in PostgreSQL: a row of `search_blocks` for each
//! block a search finds, and the vector of each file's name and text on its row of
//! `files`.
//!
//! A write of a block writes its row in its own transaction (`write_blocks`), so that
//! what was just written is found and what just went is not: the title and the body as
//! written (the body cut at `MAX_INDEXED_BODY_BYTES`), and the lexemes the analyzer
//! makes of them, the title weighed `A`, the body `B` and the nouns of the next reading
//! `D`. The analysis is work for a processor, so a transaction does at most
//! `INLINE_BYTES` of it, on a thread for blocking work; a row past that (a board that
//! comes back from the trash with its cards, an import) is written with version 0, and
//! the vector it had if it had one, which the server's index job analyzes within
//! seconds ([`Store::index_stale`](crate::Store::index_stale)), as it does every row an
//! older analyzer made.
//!
//! A file's text is extracted when it is uploaded and may be long: its row is marked
//! stale by a trigger whenever its name or text changes (`files_search_is_stale`), and
//! the index job analyzes it. The job takes the stale rows of one organization at a
//! time, a batch of at most `JOB_BATCH_BYTES`, analyzes them outside any transaction
//! and writes each only as it read it ([`job`]): it holds no row while it analyzes.
//!
//! What a block's files say is not in its row: the search joins the files the block
//! shows when it asks (`workspace_search_fts`), so a file that changes changes nothing
//! here.

use fvoci_analyzer::Analysis;
use fvoci_model::{Block, SearchKind};

use crate::error::StoreError;

/// The most of a body that is indexed, in bytes: past it a word is not found. Within
/// the positions a `tsvector` keeps for prose (see `fvoci_analyzer`, "Long texts").
pub(crate) const MAX_INDEXED_BODY_BYTES: usize = 64 * 1024;

/// The most bytes of titles and bodies one transaction analyzes itself: a card or a
/// page of up to 32 KiB is found as soon as it is written, at a cost of milliseconds
/// for most text (and about a third of a second for the worst Korean on a busy
/// machine); what is past it waits for the index job.
pub(crate) const INLINE_BYTES: usize = 32 * 1024;

pub mod job;
mod rows;

pub use job::{IndexBatch, Indexed, StaleGroup};
pub(crate) use rows::write_blocks;

/// The most bytes of text one batch of the index job analyzes, and the most rows: the
/// first row is taken whatever its size.
pub(crate) const JOB_BATCH_BYTES: usize = 256 * 1024;
const JOB_BATCH_ROWS: i64 = 64;

/// Whether `block` is one the search finds: a card, a page, an entry or a unit that is
/// no template ([`Block::is_template`]). The boards and wikis that are templates, and
/// trips, are left out when the search asks.
pub(crate) fn is_searched(block: &Block) -> bool {
    SearchKind::of_block(&block.block_type).is_some() && !block.is_template()
}

/// The longest start of `text` of at most `bytes` bytes that ends on a character.
fn cut(text: &str, bytes: usize) -> &str {
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The lexemes of a title and a body, as the vector is made of them.
#[derive(Debug, Default)]
struct Lexemes {
    title: String,
    body: String,
    added: String,
}

impl Lexemes {
    fn of(title: &str, body: &str) -> Self {
        let Analysis {
            best: title_best,
            added: title_added,
        } = fvoci_analyzer::analyze(title);
        let Analysis {
            best: body_best,
            added: body_added,
        } = fvoci_analyzer::analyze(body);
        Self {
            title: title_best.to_string(),
            body: body_best.to_string(),
            added: format!("{title_added} {body_added}"),
        }
    }

    /// The lexemes of each title and body of `texts`, in order, analyzed on one thread
    /// for blocking work: one whose analysis panicked is [`StoreError::AnalysisFailed`],
    /// and fails none of the others (nor the job, of every organization).
    async fn of_each(texts: Vec<(String, String)>) -> Vec<Result<Self, StoreError>> {
        Self::each_by(texts, Self::of).await
    }

    /// [`Lexemes::of_each`], each analyzed by `analyze`.
    async fn each_by(
        texts: Vec<(String, String)>,
        analyze: fn(&str, &str) -> Self,
    ) -> Vec<Result<Self, StoreError>> {
        let count = texts.len();
        let analyzing = move || {
            texts
                .iter()
                .map(|(title, body)| {
                    std::panic::catch_unwind(|| analyze(title, body))
                        .map_err(|_| StoreError::AnalysisFailed)
                })
                .collect()
        };
        match tokio::task::spawn_blocking(analyzing).await {
            Ok(each) => each,
            Err(_) => (0..count)
                .map(|_| Err(StoreError::AnalysisStopped))
                .collect(),
        }
    }
}

/// The vector of `lexemes`, as SQL with three bound values: the title's weighed `A`,
/// the body's `B` and the added nouns `D`.
fn push_vector(sql: &mut crate::db::Sql, lexemes: &Lexemes) {
    sql.push_bind("setweight(to_tsvector('simple', ", lexemes.title.clone())
        .push_bind(
            "), 'A') || setweight(to_tsvector('simple', ",
            lexemes.body.clone(),
        )
        .push_bind(
            "), 'B') || setweight(to_tsvector('simple', ",
            lexemes.added.clone(),
        )
        .push("), 'D')");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_on_a_character() {
        assert_eq!(cut("환불규정", 7), "환불");
        assert_eq!(cut("abc", 7), "abc");
        assert_eq!(cut("환불", 0), "");
    }

    #[tokio::test]
    async fn a_text_whose_analysis_panics_fails_alone() {
        fn analyze(title: &str, body: &str) -> Lexemes {
            assert_ne!(title, "boom", "the analysis of this text panics");
            Lexemes::of(title, body)
        }
        let texts = ["환불", "boom", "규정"].map(|title| (title.to_owned(), String::new()));
        let each = Lexemes::each_by(texts.to_vec(), analyze).await;
        assert!(
            matches!(each[..], [Ok(_), Err(StoreError::AnalysisFailed), Ok(_)]),
            "{each:?}"
        );
    }

    #[test]
    fn the_title_and_the_body_are_analyzed_apart() {
        let lexemes = Lexemes::of("환불 규정", "결제 후 7일");
        assert!(lexemes.title.contains("환불"), "{lexemes:?}");
        assert!(!lexemes.body.contains("환불"), "{lexemes:?}");
        assert!(lexemes.body.contains("결제"), "{lexemes:?}");
    }
}
