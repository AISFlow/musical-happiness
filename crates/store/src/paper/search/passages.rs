//! The passages of papers that a question to the workspace's assistant is answered from.
//!
//! What a passage holds leaves for the assistant's provider, so it is of a paper that
//! everyone in the workspace reads: never one that the asker alone does, in their own
//! library.

use std::collections::HashSet;
use std::time::Instant;

use fvoci_model::paper::{PaperScope, PaperVisibilityKind};
use fvoci_model::{OrgKind, WorkspaceRole};

use super::{PaperSearchInput, RawHit, prepare_query, run_fts};
use crate::Store;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// How many hits are read of each search: several pages of one paper are one passage.
const HITS: i64 = 20;

/// What the passages are looked for by, owned so that the reading can run in a task of its
/// own.
#[derive(Debug, Clone)]
pub struct PaperPassageQuery {
    /// Who asks.
    pub caller_id: String,
    /// The workspace whose shared papers are read.
    pub workspace_id: String,
    /// The words of the question.
    pub terms: Vec<String>,
    /// The most passages, each of another paper.
    pub limit: usize,
}

/// The page of a paper, or what is recorded of it, that matched a question best.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperPassage {
    /// The key it is cited by.
    pub citekey: String,
    /// Its title.
    pub title: String,
    /// The owner of its library item.
    pub owner_id: String,
    /// The library of its item.
    pub library_id: String,
    /// The key of its item.
    pub item_key: String,
    /// The text that matched, whole.
    pub text: String,
    /// How much of the question it holds.
    pub matched: PassageMatch,
}

/// How many of the words of a question a passage holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassageMatch {
    /// Every one.
    EveryWord,
    /// Some: no paper holds every one.
    SomeWords,
}

impl PaperPassage {
    /// The passage of `hit`; `None` for a file that is no item of a library, an item that
    /// is cited by no key, and one that is not the workspace's to read.
    fn of(hit: RawHit, matched: PassageMatch) -> Option<Self> {
        if hit.visibility != PaperVisibilityKind::Workspace {
            return None;
        }
        Some(Self {
            citekey: hit.citekey.filter(|key| !key.is_empty())?,
            title: hit.title,
            owner_id: hit.owner_id?,
            library_id: hit.library_id?,
            item_key: hit.item_key?,
            text: hit.source_text,
            matched,
        })
    }
}

impl Store {
    /// The passages of papers shared with the workspace that answer `query`, the best
    /// first, one of each paper: those that hold every word, or where none does, those
    /// that hold any. None for who does not work in the workspace now, as its documents
    /// are not read for them either. `None` if the database did not answer by `by`, which
    /// stopped it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn paper_passages(
        &self,
        query: &PaperPassageQuery,
        by: Instant,
    ) -> Result<Option<Vec<PaperPassage>>, StoreError> {
        let words = query.terms.join(" ").replace('\0', "");
        let prepared = prepare_query(&words);
        let Some((every, any)) = prepared.tsquery else {
            return Ok(Some(Vec::new()));
        };
        let input = PaperSearchInput {
            caller_id: &query.caller_id,
            workspace_id: &query.workspace_id,
            query: &words,
            scope: PaperScope::Shared,
            limit: query.limit,
            by,
        };
        self.with_conn(async |scope| {
            match works_in(scope, query, by).await? {
                Some(true) => {}
                Some(false) => return Ok(Some(Vec::new())),
                None => return Ok(None),
            }
            for (words, matched) in [
                (every, PassageMatch::EveryWord),
                (any.clone(), PassageMatch::SomeWords),
            ] {
                let tsquery = (words, any.clone());
                let mut hits = Vec::new();
                for function in ["paper_search_pages_fts(", "paper_search_items_fts("] {
                    let Some(found) =
                        run_fts(scope, function, &input, &tsquery, &prepared.nfc, HITS).await?
                    else {
                        return Ok(None);
                    };
                    hits.extend(found);
                }
                let passages = best_of_each(hits, query.limit, matched);
                if !passages.is_empty() {
                    return Ok(Some(passages));
                }
            }
            Ok(Some(Vec::new()))
        })
        .await
    }
}

/// Whether who asks works in the workspace now: a member of it who is no guest, the
/// workspace and its organization live, and no personal space. The helpers of the search
/// do not ask it. `None` if the database did not answer by `by`.
async fn works_in(
    scope: &mut Scope<'_>,
    query: &PaperPassageQuery,
    by: Instant,
) -> Result<Option<bool>, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT 1 FROM workspaces AS w JOIN organizations AS o ON o.id = w.org_id \
         JOIN workspace_members AS wm ON wm.workspace_id = w.id",
    );
    sql.push(&scope.same_organization(&[("wm", "w")]))
        .push_bind(" AND wm.user_id = ", Id(&query.caller_id))
        .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str())
        .push_bind(" WHERE w.id = ", Id(&query.workspace_id))
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_bind(" AND o.kind <> ", OrgKind::Personal.as_str());
    let rows = scope.fetch_all_by(sql, by).await?;
    Ok(rows.map(|rows| !rows.is_empty()))
}

/// The best passage of each paper among `hits`, at most `limit` of them.
fn best_of_each(mut hits: Vec<RawHit>, limit: usize, matched: PassageMatch) -> Vec<PaperPassage> {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut cited = HashSet::new();
    hits.into_iter()
        .filter_map(|hit| PaperPassage::of(hit, matched))
        .filter(|passage| cited.insert(passage.citekey.clone()))
        .take(limit)
        .collect()
}
