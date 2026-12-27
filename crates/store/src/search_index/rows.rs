//! The rows of `search_blocks` as a write of their blocks leaves them: many in one
//! statement, whose text is the same however many they are.

use std::collections::{HashMap, HashSet};

use fvoci_analyzer::ANALYZER_VERSION;
use fvoci_model::Block;

use super::{Lexemes, MAX_INDEXED_BODY_BYTES, cut, is_searched};
use crate::db::{Ids, Param, Scope, Time};
use crate::error::StoreError;

/// The most rows one statement writes, and the most bytes of titles and bodies: a
/// transaction may write a thousand cards of [`MAX_INDEXED_BODY_BYTES`] each, and the
/// store holds one statement's part of them at a time.
const ROWS_AT_ONCE: usize = 500;
const BYTES_AT_ONCE: usize = 1024 * 1024;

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
    let (found, gone): (Vec<&Block>, Vec<&Block>) =
        blocks.iter().partition(|block| is_searched(block));
    if !gone.is_empty() {
        let gone: Vec<&str> = gone.iter().map(|block| block.id.as_str()).collect();
        let mut sql = scope.sql("DELETE FROM search_blocks WHERE block_id = ANY(");
        sql.changing_no_access().bind(Ids(&gone)).push(")");
        scope.execute(sql).await?;
    }
    if found.is_empty() {
        return Ok(());
    }
    let orgs = Orgs::of(scope, &found).await?;
    let mut rows = Rows::default();
    for block in found {
        let body = block
            .body
            .as_ref()
            .map_or_else(String::new, fvoci_model::Body::text);
        let body = cut(&body, MAX_INDEXED_BODY_BYTES);
        if !rows.have_room_for(block, body) {
            std::mem::take(&mut rows).write(scope).await?;
        }
        let analysis = if scope.take_search_inline(block.title.len() + body.len()) {
            Analysis::Inline
        } else {
            Analysis::LeftToJob
        };
        rows.push(orgs.of_block(block)?, block, body, analysis);
    }
    rows.write(scope).await
}

/// The organizations of blocks: the scope's, or each one's board's where the scope
/// reaches every organization.
enum Orgs {
    Scope(String),
    OfContainers(HashMap<String, String>),
}

impl Orgs {
    async fn of(scope: &mut Scope<'_>, blocks: &[&Block]) -> Result<Self, StoreError> {
        if let Some(org_id) = scope.org_id() {
            return Ok(Self::Scope(org_id));
        }
        let mut containers: Vec<&str> = blocks
            .iter()
            .map(|block| block.container_id.as_str())
            .collect();
        containers.sort_unstable();
        containers.dedup();
        let mut sql = scope.sql("SELECT id, org_id FROM containers WHERE id = ANY(");
        sql.bind(Ids(&containers)).push(")");
        let mut orgs = HashMap::with_capacity(containers.len());
        for row in scope.fetch_all(sql).await? {
            orgs.insert(row.id(0)?, row.id(1)?);
        }
        Ok(Self::OfContainers(orgs))
    }

    fn of_block(&self, block: &Block) -> Result<&str, StoreError> {
        match self {
            Self::Scope(org_id) => Ok(org_id),
            Self::OfContainers(orgs) => orgs
                .get(&block.container_id)
                .map(String::as_str)
                .ok_or_else(|| StoreError::NotFound(format!("board {}", block.container_id))),
        }
    }
}

/// Who analyzes the text of a row: this transaction, or the index job.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Analysis {
    Inline,
    LeftToJob,
}

/// The rows one statement writes, a column each.
#[derive(Default)]
struct Rows {
    org_ids: Vec<String>,
    block_ids: Vec<String>,
    /// The same, to be asked for one.
    told: HashSet<String>,
    /// Each one's title and body.
    texts: Vec<(String, String)>,
    analyses: Vec<Analysis>,
    bytes: usize,
}

impl Rows {
    /// Whether the row of `block`, whose text is `body`, may join these: a statement
    /// writes a row once, so a block told twice is written by one after the other, as
    /// the last says.
    fn have_room_for(&self, block: &Block, body: &str) -> bool {
        self.block_ids.is_empty()
            || (self.block_ids.len() < ROWS_AT_ONCE
                && self.bytes + block.title.len() + body.len() <= BYTES_AT_ONCE
                && !self.told.contains(&block.id))
    }

    fn push(&mut self, org_id: &str, block: &Block, body: &str, analysis: Analysis) {
        self.bytes += block.title.len() + body.len();
        self.org_ids.push(org_id.to_owned());
        self.block_ids.push(block.id.clone());
        self.told.insert(block.id.clone());
        self.texts.push((block.title.clone(), body.to_owned()));
        self.analyses.push(analysis);
    }

    /// The lexemes of each row: `None` of one left to the job, and of one whose analysis
    /// panicked, which is left to it too (and fails neither the write nor the request).
    async fn analyzed(&self) -> Result<Vec<Option<Lexemes>>, StoreError> {
        let inline: Vec<(String, String)> = self
            .texts
            .iter()
            .zip(&self.analyses)
            .filter(|&(_, &analysis)| analysis == Analysis::Inline)
            .map(|(text, _)| text.clone())
            .collect();
        let mut analyzed = if inline.is_empty() {
            Vec::new()
        } else {
            Lexemes::of_each(inline).await
        }
        .into_iter();
        self.analyses
            .iter()
            .map(|&analysis| {
                if analysis == Analysis::LeftToJob {
                    return Ok(None);
                }
                match analyzed.next() {
                    Some(Ok(lexemes)) => Ok(Some(lexemes)),
                    Some(Err(StoreError::AnalysisFailed)) => Ok(None),
                    Some(Err(error)) => Err(error),
                    None => Err(StoreError::AnalysisStopped),
                }
            })
            .collect()
    }

    async fn write(self, scope: &mut Scope<'_>) -> Result<(), StoreError> {
        let mut versions = Vec::with_capacity(self.block_ids.len());
        let [mut of_titles, mut of_bodies, mut added] = [const { Vec::new() }; 3];
        for lexemes in self.analyzed().await? {
            versions.push(lexemes.as_ref().map_or(0, |_| i64::from(ANALYZER_VERSION)));
            let lexemes = lexemes.unwrap_or_default();
            of_titles.push(lexemes.title);
            of_bodies.push(lexemes.body);
            added.push(lexemes.added);
        }
        let (titles, bodies) = self.texts.into_iter().unzip();
        let texts = |texts| Param::OptTexts(Some(texts));
        let now = scope.now_millis();
        let mut sql = scope.sql(
            "INSERT INTO search_blocks \
             (org_id, block_id, title, body, search_vector, analyzer_version, updated_at) \
             SELECT org_id, block_id, title, body, \
             setweight(to_tsvector('simple', of_title), 'A') \
             || setweight(to_tsvector('simple', of_body), 'B') \
             || setweight(to_tsvector('simple', added), 'D'), version, ",
        );
        sql.changing_no_access()
            .bind(Time(now))
            .push_bind("::timestamptz FROM unnest(", Ids(&self.org_ids))
            .push_bind("::uuid[], ", Ids(&self.block_ids))
            .push_bind("::uuid[], ", texts(titles))
            .push_bind("::text[], ", texts(bodies))
            .push_bind("::text[], ", texts(of_titles))
            .push_bind("::text[], ", texts(of_bodies))
            .push_bind("::text[], ", texts(added))
            .push_bind("::text[], ", Param::Ints(versions))
            .push(
                // A row left to the job keeps the vector it had until the job makes its own.
                "::bigint[]) AS t (org_id, block_id, title, body, of_title, of_body, added, \
                 version) ON CONFLICT (org_id, block_id) DO UPDATE SET title = EXCLUDED.title, \
                 body = EXCLUDED.body, search_vector = CASE WHEN EXCLUDED.analyzer_version = 0 \
                 THEN search_blocks.search_vector ELSE EXCLUDED.search_vector END, \
                 analyzer_version = EXCLUDED.analyzer_version, updated_at = EXCLUDED.updated_at",
            );
        scope.execute(sql).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: &str) -> Block {
        Block {
            id: id.to_owned(),
            title: "title".to_owned(),
            ..Block::default()
        }
    }

    /// A statement writes a row once: it takes a block told again no more than one past its
    /// rows or its bytes, and the first whatever its size.
    #[test]
    fn a_statement_takes_each_block_once_within_its_rows_and_bytes() {
        let body = "x".repeat(MAX_INDEXED_BODY_BYTES);
        let mut rows = Rows::default();
        assert!(rows.have_room_for(&block("first"), &"x".repeat(BYTES_AT_ONCE)));
        rows.push("org", &block("first"), &body, Analysis::Inline);
        assert!(!rows.have_room_for(&block("first"), ""), "told again");
        assert!(rows.have_room_for(&block("second"), ""));

        let taken = (0..ROWS_AT_ONCE)
            .take_while(|n| {
                let next = block(&n.to_string());
                let room = rows.have_room_for(&next, &body);
                if room {
                    rows.push("org", &next, &body, Analysis::LeftToJob);
                }
                room
            })
            .count();
        assert_eq!(taken + 1, BYTES_AT_ONCE / (body.len() + "title".len()));
        assert!(rows.have_room_for(&block("small"), ""));

        let mut rows = Rows::default();
        for n in 0..ROWS_AT_ONCE {
            assert!(rows.have_room_for(&block(&n.to_string()), ""));
            rows.push("org", &block(&n.to_string()), "", Analysis::LeftToJob);
        }
        assert!(!rows.have_room_for(&block("one more"), ""));
    }
}
