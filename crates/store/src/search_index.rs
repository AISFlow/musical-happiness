//! The index of the workspace search in PostgreSQL: a row of `search_blocks` for each
//! block a search finds, and the vector of each file's name and text on its row of
//! `files`.
//!
//! A write of a block writes its row in its own transaction ([`write_blocks`]), so that
//! what was just written is found and what just went is not: the title and the body as
//! written (the body cut at [`MAX_INDEXED_BODY_BYTES`]), and the lexemes the analyzer
//! makes of them, the title weighed `A`, the body `B` and the nouns of the next reading
//! `D`. The analysis is work for a processor, so a transaction does at most
//! [`INLINE_BYTES`] of it, on a thread for blocking work; a row past that (a board that
//! comes back from the trash with its cards, an import) is written with an empty vector
//! and version 0, which the server's index job analyzes within seconds
//! ([`Store::index_stale_blocks`]), as it does every row an older analyzer made.
//!
//! A file's text is extracted when it is uploaded and may be long: its row is marked
//! stale by a trigger whenever its name or text changes (`files_search_is_stale`), and
//! the index job analyzes it ([`Store::index_stale_files`]). The job takes the stale rows
//! with `FOR UPDATE SKIP LOCKED`, a batch of at most [`JOB_BATCH_BYTES`], and holds them
//! while it analyzes: a write of one of them waits for it, then writes after it.
//!
//! What a block's files say is not in its row: the search joins the files the block
//! shows when it asks (`workspace_search_fts`), so a file that changes changes nothing
//! here.

use fvoci_analyzer::{ANALYZER_VERSION, Analysis};
use fvoci_model::{Block, SearchKind};

use crate::Store;
use crate::db::{Id, Ids, RowLock, Scope, Time};
use crate::error::StoreError;

/// The most of a body that is indexed, in bytes: past it a word is not found. Within
/// the positions a `tsvector` keeps for prose (see `fvoci_analyzer`, "Long texts").
pub(crate) const MAX_INDEXED_BODY_BYTES: usize = 64 * 1024;

/// The most bytes of titles and bodies one transaction analyzes itself: a card or a
/// page of up to 32 KiB is found as soon as it is written, at a cost of milliseconds
/// for most text (and about a third of a second for the worst Korean on a busy
/// machine); what is past it waits for the index job.
pub(crate) const INLINE_BYTES: usize = 32 * 1024;

/// The most bytes of text one run of the index job analyzes and holds rows for, and
/// the most rows: the first row is taken whatever its size.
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

    /// Analyzed on a thread for blocking work.
    async fn of_owned(title: String, body: String) -> Result<Self, StoreError> {
        match tokio::task::spawn_blocking(move || Self::of(&title, &body)).await {
            Ok(lexemes) => Ok(lexemes),
            // The analyzer does not panic: one that did is passed on as it was.
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(StoreError::AnalysisStopped),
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

/// Writes the rows of `blocks` as they were just stored: the row of each that the
/// search finds, analyzed while the transaction's budget lasts and stale past it, and
/// none of each that it does not (a card that became a template).
///
/// # Errors
///
/// Returns [`StoreError::Database`] if a statement fails.
pub(crate) async fn write_blocks(
    scope: &mut Scope<'_>,
    blocks: &[&Block],
) -> Result<(), StoreError> {
    let gone: Vec<&str> = blocks
        .iter()
        .filter(|block| !is_searched(block))
        .map(|block| block.id.as_str())
        .collect();
    if !gone.is_empty() {
        let mut sql = scope.sql("DELETE FROM search_blocks WHERE block_id = ANY(");
        sql.changing_no_access().bind(Ids(&gone)).push(")");
        scope.execute(sql).await?;
    }
    for block in blocks.iter().filter(|block| is_searched(block)) {
        write_block(scope, block).await?;
    }
    Ok(())
}

/// Writes the row of `block`, which the search finds.
async fn write_block(scope: &mut Scope<'_>, block: &Block) -> Result<(), StoreError> {
    let title = block.title.clone();
    let body_text = block
        .body
        .as_ref()
        .map_or_else(String::new, fvoci_model::Body::text);
    let body = cut(&body_text, MAX_INDEXED_BODY_BYTES).to_owned();
    let lexemes = if scope.take_search_inline(title.len() + body.len()) {
        Some(Lexemes::of_owned(title.clone(), body.clone()).await?)
    } else {
        None
    };
    let org_id = block_org(scope, block).await?;
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO search_blocks \
         (org_id, block_id, title, body, search_vector, analyzer_version, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&org_id))
        .push_bind(", ", Id(&block.id))
        .push_bind(", ", title)
        .push_bind(", ", body)
        .push(", ");
    let version = if let Some(lexemes) = &lexemes {
        push_vector(&mut sql, lexemes);
        i64::from(ANALYZER_VERSION)
    } else {
        sql.push("''::tsvector");
        0
    };
    sql.push_bind(", ", version)
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, block_id) DO UPDATE SET title = EXCLUDED.title, \
             body = EXCLUDED.body, search_vector = EXCLUDED.search_vector, \
             analyzer_version = EXCLUDED.analyzer_version, updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// The organization of `block`: the scope's, or its board's where the scope reaches
/// every organization.
async fn block_org(scope: &mut Scope<'_>, block: &Block) -> Result<String, StoreError> {
    if let Some(org_id) = scope.org_id() {
        return Ok(org_id);
    }
    let mut sql = scope.sql("SELECT org_id FROM containers WHERE id = ");
    sql.bind(Id(&block.container_id));
    scope
        .first(sql)
        .await?
        .ok_or_else(|| StoreError::NotFound(format!("board {}", block.container_id)))
}

/// A stale row taken by the index job.
#[derive(Debug)]
struct Stale {
    org_id: String,
    id: String,
    title: String,
    body: String,
}

/// Takes the first rows of `taken`, at least one, while they come to at most
/// [`JOB_BATCH_BYTES`].
fn within_batch(taken: Vec<Stale>) -> Vec<Stale> {
    let mut bytes = 0_usize;
    let mut kept = Vec::new();
    for row in taken {
        bytes = bytes.saturating_add(row.title.len() + row.body.len());
        if !kept.is_empty() && bytes > JOB_BATCH_BYTES {
            break;
        }
        kept.push(row);
    }
    kept
}

impl Store {
    /// Analyzes a batch of the rows of `search_blocks` that are stale: written past a
    /// transaction's budget (version 0) or by an older analyzer. Taken with
    /// `FOR UPDATE SKIP LOCKED` across every organization, and held while they are
    /// analyzed. Returns how many were analyzed: none when none is stale.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn index_stale_blocks(&self) -> Result<usize, StoreError> {
        self.transaction(async |scope| {
            let skipping = scope.skipping_held(RowLock::Update);
            let mut sql = scope.sql(
                "SELECT org_id, block_id, title, body FROM search_blocks \
                 WHERE analyzer_version < ",
            );
            sql.bind(i64::from(ANALYZER_VERSION))
                .push(" ORDER BY analyzer_version, org_id, block_id")
                .push_bind(" LIMIT ", JOB_BATCH_ROWS)
                .push_lock(skipping);
            let rows = scope.fetch_all(sql).await?;
            let taken = rows
                .iter()
                .map(|row| {
                    Ok(Stale {
                        org_id: row.id(0)?,
                        id: row.id(1)?,
                        title: row.text(2)?,
                        body: row.text(3)?,
                    })
                })
                .collect::<Result<Vec<_>, StoreError>>()?;
            let batch = within_batch(taken);
            for row in &batch {
                let lexemes = Lexemes::of_owned(row.title.clone(), row.body.clone()).await?;
                let mut sql = scope.sql("UPDATE search_blocks SET search_vector = ");
                sql.changing_no_access();
                push_vector(&mut sql, &lexemes);
                sql.push_bind(", analyzer_version = ", i64::from(ANALYZER_VERSION))
                    .push_bind(" WHERE org_id = ", Id(&row.org_id))
                    .push_bind(" AND block_id = ", Id(&row.id));
                scope.execute(sql).await?;
            }
            Ok(batch.len())
        })
        .await
    }

    /// Analyzes a batch of the files whose vector is stale: new, renamed, with new
    /// text, or of an older analyzer. Their name weighs `A` and their text `B`. Taken and
    /// held as [`Self::index_stale_blocks`] takes the blocks. Returns how many were
    /// analyzed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn index_stale_files(&self) -> Result<usize, StoreError> {
        self.transaction(async |scope| {
            let skipping = scope.skipping_held(RowLock::Update);
            let mut sql = scope.sql(
                "SELECT org_id, id, original_name, search_text FROM files \
                 WHERE analyzer_version < ",
            );
            sql.bind(i64::from(ANALYZER_VERSION))
                .push(" ORDER BY analyzer_version, org_id, id")
                .push_bind(" LIMIT ", JOB_BATCH_ROWS)
                .push_lock(skipping);
            let rows = scope.fetch_all(sql).await?;
            let taken = rows
                .iter()
                .map(|row| {
                    Ok(Stale {
                        org_id: row.id(0)?,
                        id: row.id(1)?,
                        title: row.text(2)?,
                        body: row.text(3)?,
                    })
                })
                .collect::<Result<Vec<_>, StoreError>>()?;
            let batch = within_batch(taken);
            for row in &batch {
                let text = cut(&row.body, MAX_INDEXED_BODY_BYTES * 2).to_owned();
                let lexemes = Lexemes::of_owned(row.title.clone(), text).await?;
                let mut sql = scope.sql("UPDATE files SET search_vector = ");
                sql.changing_no_access();
                push_vector(&mut sql, &lexemes);
                sql.push_bind(", analyzer_version = ", i64::from(ANALYZER_VERSION))
                    .push_bind(" WHERE org_id = ", Id(&row.org_id))
                    .push_bind(" AND id = ", Id(&row.id));
                scope.execute(sql).await?;
            }
            Ok(batch.len())
        })
        .await
    }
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

    #[test]
    fn a_batch_takes_its_first_row_whatever_its_size_and_stops_at_its_bytes() {
        let row = |bytes: usize| Stale {
            org_id: String::new(),
            id: String::new(),
            title: String::new(),
            body: "a".repeat(bytes),
        };
        assert_eq!(
            within_batch(vec![row(JOB_BATCH_BYTES * 2), row(1)]).len(),
            1
        );
        assert_eq!(
            within_batch(vec![
                row(JOB_BATCH_BYTES / 2),
                row(JOB_BATCH_BYTES / 2),
                row(1)
            ])
            .len(),
            2
        );
        assert!(within_batch(Vec::new()).is_empty());
    }

    #[test]
    fn the_title_and_the_body_are_analyzed_apart() {
        let lexemes = Lexemes::of("환불 규정", "결제 후 7일");
        assert!(lexemes.title.contains("환불"), "{lexemes:?}");
        assert!(!lexemes.body.contains("환불"), "{lexemes:?}");
        assert!(lexemes.body.contains("결제"), "{lexemes:?}");
    }
}
