//! PostgreSQL 18 paper search (`ts_rank` over a bounded candidate set + `pg_trgm`
//! tie-breaker/fallback) enforcing owner/workspace visibility inside the organization of
//! `fvoci.org`, under a statement deadline.
//!
//! What was typed is cut before anything is made of it: the analyzer asks for its first
//! 1,024 characters ([`fvoci_analyzer::analyze_query`]), a substring is looked for by its
//! first [`TRGM_MAX_QUERY_CHARS`], and ranking weighs at most
//! [`fvoci_analyzer::RANK_LEXEMES`] lexemes ([`fvoci_analyzer::Query::rank_tsquery`]).
//! Each helper ranks a bounded number of what matched, taken in the index's order: an
//! answer whose query was cut, or of which more matched than were ranked, says so
//! ([`PaperSearchResult::query_cut`]).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use fvoci_model::dav::library_item::LibraryAuthor;
use fvoci_model::paper::{
    PAPER_SEARCH_DEFAULT_LIMIT, PAPER_SEARCH_MAX_LIMIT, PaperScope, PaperSearchHit,
    PaperVisibilityKind,
};
use unicode_normalization::UnicodeNormalization as _;

use super::snippet::extract_nfc_snippet;
use crate::Store;
use crate::db::{Id, Ids, Row, Scope};
use crate::error::StoreError;
use crate::search_text::has_trigram;

/// The most characters of what was typed that a substring search (`ILIKE`, and the
/// `word_similarity` that ranks it) looks for: a substring longer than this is no
/// substring anyone types, and each character more is trigrams more to look up.
pub const TRGM_MAX_QUERY_CHARS: usize = 256;

/// Inputs to [`Store::search_papers`].
#[derive(Debug, Clone)]
pub struct PaperSearchInput<'a> {
    /// Authenticated caller user UUID.
    pub caller_id: &'a str,
    /// Active workspace UUID for workspace-shared items and DAV files.
    pub workspace_id: &'a str,
    /// Raw query string typed by the user or agent.
    pub query: &'a str,
    /// Visibility scope filter (`all`, `mine`, `shared`).
    pub scope: PaperScope,
    /// Maximum hits to return (`1..=50`).
    pub limit: usize,
    /// When the search is to be answered by: each statement is stopped by then.
    pub by: Instant,
}

/// Output of [`Store::search_papers`].
#[derive(Debug, Clone, PartialEq)]
pub struct PaperSearchResult {
    /// Ranked paper/page hits.
    pub hits: Vec<PaperSearchHit>,
    /// True when the answer may leave out what matched best: the query was cut (the
    /// analyzer's 1,024 characters, or the [`TRGM_MAX_QUERY_CHARS`] a substring is looked
    /// for by, where it was), or more matched than a helper ranks.
    pub query_cut: bool,
}

pub(crate) struct PreparedQuery {
    /// The first [`TRGM_MAX_QUERY_CHARS`] of what was typed, trimmed, in NFC: what a
    /// substring search looks for. Empty for nothing typed.
    nfc: String,
    /// Whether what was typed is longer than [`Self::nfc`].
    nfc_cut: bool,
    /// What the analyzed vectors are matched with, and what they are ranked with.
    tsquery: Option<(String, String)>,
    query_cut: bool,
    /// The words a snippet marks, the longest first.
    pub(crate) needles: Vec<String>,
}

pub(crate) struct RawHit {
    owner_id: Option<String>,
    library_id: Option<String>,
    item_key: Option<String>,
    dav_node_id: Option<String>,
    visibility: PaperVisibilityKind,
    title: String,
    authors: Option<Vec<LibraryAuthor>>,
    year: Option<i32>,
    doi: Option<String>,
    venue: Option<String>,
    citekey: Option<String>,
    page_number: Option<u32>,
    source_text: String,
    score: f64,
    /// Whether more matched than the helper ranked.
    cut: bool,
}

/// The first `bound` characters of `text`: what is cut before anything is made of it.
fn first_chars(text: &str, bound: usize) -> &str {
    text.char_indices()
        .nth(bound)
        .map_or(text, |(end, _)| &text[..end])
}

pub(crate) fn prepare_query(raw: &str) -> PreparedQuery {
    let raw = raw.trim();
    let analyzed = fvoci_analyzer::analyze_query(raw);
    let head = first_chars(raw, TRGM_MAX_QUERY_CHARS);
    let nfc_cut = head.len() < raw.len();
    let nfc: String = head.nfc().collect();
    let mut seen = HashSet::new();
    let mut needles = Vec::new();
    for word in nfc.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '"')) {
        let low = word.trim().to_lowercase();
        if low.chars().count() >= 2 && seen.insert(low.clone()) {
            needles.push(low);
        }
    }
    if let Some(query) = &analyzed {
        for lexeme in query.lexemes().take(fvoci_analyzer::RANK_LEXEMES) {
            if lexeme.chars().count() >= 2 && seen.insert(lexeme.to_owned()) {
                needles.push(lexeme.to_owned());
            }
        }
    }
    needles.sort_by(|a, b| {
        b.chars()
            .count()
            .cmp(&a.chars().count())
            .then_with(|| a.cmp(b))
    });
    PreparedQuery {
        nfc,
        nfc_cut,
        query_cut: analyzed.as_ref().is_some_and(fvoci_analyzer::Query::is_cut),
        tsquery: analyzed.map(|query| (query.tsquery(), query.rank_tsquery())),
        needles,
    }
}

fn escape_ilike(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    out.push('%');
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

pub(crate) fn scope_str(scope: PaperScope) -> &'static str {
    match scope {
        PaperScope::All => "all",
        PaperScope::Mine => "mine",
        PaperScope::Shared => "shared",
    }
}

fn parse_raw_authors(row: &Row) -> Result<Option<Vec<LibraryAuthor>>, StoreError> {
    let json = row.json(6, "authors")?;
    if json.is_null() {
        return Ok(None);
    }
    serde_json::from_value(json)
        .map(Some)
        .map_err(|e| StoreError::Corrupt {
            column: "authors",
            reason: e.to_string(),
        })
}

fn decode_raw_hit(row: &Row) -> Result<RawHit, StoreError> {
    let visibility = if row.text(4)? == "workspace" {
        PaperVisibilityKind::Workspace
    } else {
        PaperVisibilityKind::Owner
    };
    Ok(RawHit {
        owner_id: row.opt_id(0)?,
        library_id: row.opt_text(1)?,
        item_key: row.opt_text(2)?,
        dav_node_id: row.opt_id(3)?,
        visibility,
        title: row.text(5)?,
        authors: parse_raw_authors(row)?,
        year: row.opt_int(7)?.and_then(|y| i32::try_from(y).ok()),
        doi: row.opt_text(8)?,
        venue: row.opt_text(9)?,
        citekey: row.opt_text(10)?,
        page_number: row.opt_int(11)?.and_then(|p| u32::try_from(p).ok()),
        source_text: row.text(12)?,
        score: row.float(13)?,
        cut: row.bool(14)?,
    })
}

/// The hits of the helper `function` (`paper_search_pages_fts(` or
/// `paper_search_items_fts(`) for the analyzed query, under the deadline.
async fn run_fts(
    scope: &mut Scope<'_>,
    function: &'static str,
    input: &PaperSearchInput<'_>,
    (tsquery, rank_tsquery): &(String, String),
    trgm_query: &str,
    fetch_limit: i64,
) -> Result<Option<Vec<RawHit>>, StoreError> {
    let mut sql = scope.sql(["SELECT * FROM ", function]);
    sql.bind(Id(input.caller_id))
        .push_bind(", ", Id(input.workspace_id))
        .push_bind(", ", scope_str(input.scope))
        .push_bind(", ", tsquery.as_str())
        .push_bind("::tsquery, ", rank_tsquery.as_str())
        .push_bind("::tsquery, ", trgm_query)
        .push_bind(", ", fetch_limit)
        .push("::integer)");
    decode_by(scope, sql, input.by).await
}

async fn run_trgm_fallback(
    scope: &mut Scope<'_>,
    input: &PaperSearchInput<'_>,
    trgm_query: &str,
    fetch_limit: i64,
) -> Result<Option<Vec<RawHit>>, StoreError> {
    let like_pat = escape_ilike(trgm_query);
    let mut hits = Vec::new();
    for function in ["paper_search_pages_trgm(", "paper_search_items_trgm("] {
        let mut sql = scope.sql(["SELECT * FROM ", function]);
        sql.bind(Id(input.caller_id))
            .push_bind(", ", Id(input.workspace_id))
            .push_bind(", ", scope_str(input.scope))
            .push_bind(", ", &like_pat)
            .push_bind(", ", trgm_query)
            .push_bind(", ", fetch_limit)
            .push("::integer)");
        let Some(found) = decode_by(scope, sql, input.by).await? else {
            return Ok(None);
        };
        hits.extend(found);
    }
    Ok(Some(hits))
}

/// The hits of one helper's statement, run under the deadline `by`; `None` if it was
/// stopped there.
pub(crate) async fn decode_by(
    scope: &mut Scope<'_>,
    sql: crate::db::Sql,
    by: Instant,
) -> Result<Option<Vec<RawHit>>, StoreError> {
    let Some(rows) = scope.fetch_all_by(sql, by).await? else {
        return Ok(None);
    };
    rows.iter()
        .map(decode_raw_hit)
        .collect::<Result<_, _>>()
        .map(Some)
}

pub(crate) fn finalize_hits(
    raw_hits: Vec<RawHit>,
    needles: &[String],
    limit: usize,
) -> Vec<PaperSearchHit> {
    let mut sorted = raw_hits;
    sorted.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.page_number.cmp(&b.page_number))
    });
    let mut seen = HashSet::new();
    let mut hits = Vec::with_capacity(limit);
    for raw in sorted {
        let key = (
            raw.owner_id.clone(),
            raw.library_id.clone(),
            raw.item_key.clone(),
            raw.dav_node_id.clone(),
            raw.page_number,
        );
        if !seen.insert(key) {
            continue;
        }
        let (snippet, highlights) = extract_nfc_snippet(&raw.source_text, needles);
        hits.push(PaperSearchHit {
            can_open_file: raw.dav_node_id.is_some(),
            owner_id: raw.owner_id,
            library_id: raw.library_id,
            item_key: raw.item_key,
            dav_node_id: raw.dav_node_id,
            visibility: raw.visibility,
            title: raw.title,
            authors: raw.authors,
            year: raw.year,
            doi: raw.doi,
            venue: raw.venue,
            citekey: raw.citekey,
            page_number: raw.page_number,
            piece_kind: None,
            snippet,
            highlights,
            score: raw.score,
        });
        if hits.len() >= limit {
            break;
        }
    }
    hits
}

/// Says of each hit on a page of a file what the file's pieces are (pages or passages), as
/// the worker told them from the file's bytes. The statement runs under the search's
/// deadline `by`; `Ok(false)` if it was stopped there.
pub(crate) async fn mark_piece_kinds(
    scope: &mut Scope<'_>,
    hits: &mut [PaperSearchHit],
    by: Instant,
) -> Result<bool, StoreError> {
    let nodes: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.page_number.is_some())
        .filter_map(|hit| hit.dav_node_id.as_deref())
        .collect();
    if nodes.is_empty() {
        return Ok(true);
    }
    let mut sql = scope.sql(
        "SELECT dav_node_id, piece_kind FROM library_ingest_jobs \
         WHERE piece_kind IS NOT NULL AND dav_node_id = ANY(",
    );
    sql.bind(Ids(&nodes)).push(")");
    let Some(rows) = scope.fetch_all_by(sql, by).await? else {
        return Ok(false);
    };
    let mut kinds = HashMap::new();
    for row in rows {
        if let Some(kind) = super::jobs::decode_piece_kind(row.opt_text(1)?)? {
            kinds.insert(row.id(0)?, kind);
        }
    }
    for hit in hits {
        let node = hit
            .dav_node_id
            .as_ref()
            .filter(|_| hit.page_number.is_some());
        hit.piece_kind = node.and_then(|node| kinds.get(node)).copied();
    }
    Ok(true)
}

impl Store {
    /// The owner of the paper search helpers if the row-level security policies hold it:
    /// the helpers run as their owner, and an owner that is neither a superuser nor
    /// `BYPASSRLS` keeps the policies, under which their indexes go unused (each search
    /// then reads every page of the organization). `None` for an owner past them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the catalog cannot be read.
    pub async fn paper_search_owner_under_the_wall(&self) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql(
                "SELECT r.rolname::text FROM pg_proc p JOIN pg_roles r ON r.oid = p.proowner \
                 WHERE p.pronamespace = (SELECT oid FROM pg_namespace \
                   WHERE nspname = current_schema()) \
                 AND p.proname IN ('paper_search_pages_fts', 'paper_search_items_fts', \
                   'paper_search_pages_trgm', 'paper_search_items_trgm') \
                 AND NOT (r.rolsuper OR r.rolbypassrls) ORDER BY 1 LIMIT 1",
            );
            scope.first(sql).await
        })
        .await
    }

    /// Searches visible library pages and bibliographic metadata using `fvoci-analyzer`
    /// (`ts_rank` over a bounded candidate set + `pg_trgm` tie-breaker and fallback).
    /// `None` if the database did not answer by `input.by`, which stopped it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn search_papers(
        &self,
        input: &PaperSearchInput<'_>,
    ) -> Result<Option<PaperSearchResult>, StoreError> {
        let limit = if input.limit == 0 {
            PAPER_SEARCH_DEFAULT_LIMIT
        } else {
            input.limit.min(PAPER_SEARCH_MAX_LIMIT)
        };
        let prepared = prepare_query(input.query);
        // No text holds a NUL, which PostgreSQL takes in no text: it finds nothing.
        if prepared.nfc.is_empty() || prepared.nfc.contains('\0') {
            return Ok(Some(PaperSearchResult {
                hits: Vec::new(),
                query_cut: false,
            }));
        }
        let fetch_limit = i64::try_from(limit.saturating_mul(2)).unwrap_or(100);
        let found = self
            .with_conn(async |scope| {
                let mut combined = Vec::new();
                if let Some(tsquery) = &prepared.tsquery {
                    for function in ["paper_search_pages_fts(", "paper_search_items_fts("] {
                        let Some(found) =
                            run_fts(scope, function, input, tsquery, &prepared.nfc, fetch_limit)
                                .await?
                        else {
                            return Ok(None);
                        };
                        combined.extend(found);
                    }
                }
                let mut by_letters = false;
                if combined.len() < limit && has_trigram(&prepared.nfc) {
                    let Some(found) =
                        run_trgm_fallback(scope, input, &prepared.nfc, fetch_limit).await?
                    else {
                        return Ok(None);
                    };
                    combined.extend(found);
                    by_letters = true;
                }
                let ranked_some = combined.iter().any(|hit| hit.cut);
                let mut hits = finalize_hits(combined, &prepared.needles, limit);
                if !mark_piece_kinds(scope, &mut hits, input.by).await? {
                    return Ok(None);
                }
                Ok(Some((hits, ranked_some, by_letters)))
            })
            .await?;
        Ok(found.map(|(hits, ranked_some, by_letters)| {
            let query_cut = prepared.query_cut || ranked_some || (by_letters && prepared.nfc_cut);
            PaperSearchResult { hits, query_cut }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_substring_is_looked_for_by_its_first_characters_and_says_it_was_cut() {
        let long = format!("  {}  ", "가".repeat(TRGM_MAX_QUERY_CHARS + 44));
        let prepared = prepare_query(&long);
        assert_eq!(prepared.nfc.chars().count(), TRGM_MAX_QUERY_CHARS);
        assert!(prepared.nfc_cut, "300 characters are more than 256");
        let at = "가".repeat(TRGM_MAX_QUERY_CHARS);
        assert!(!prepare_query(&at).nfc_cut, "256 are all of it");
    }
}
