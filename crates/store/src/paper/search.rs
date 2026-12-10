//! PostgreSQL 18 paper search (`ts_rank_cd` primary + `pg_trgm` tie-breaker/fallback)
//! enforcing `org_wall` RLS and owner/workspace visibility.

use std::collections::{HashMap, HashSet};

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

/// Minimum characters required before running the `pg_trgm` `ILIKE` fallback so the
/// `gin_trgm_ops` index always has at least one trigram and never falls back to a seq scan.
const TRGM_MIN_QUERY_CHARS: usize = 3;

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
}

/// Output of [`Store::search_papers`].
#[derive(Debug, Clone, PartialEq)]
pub struct PaperSearchResult {
    /// Ranked paper/page hits.
    pub hits: Vec<PaperSearchHit>,
    /// True when the analyzer clipped the query at its 1,024-character bound.
    pub query_cut: bool,
}

struct PreparedQuery {
    nfc: String,
    tsquery: Option<String>,
    query_cut: bool,
    needles: Vec<String>,
}

struct RawHit {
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
}

fn prepare_query(raw: &str) -> PreparedQuery {
    let nfc: String = raw.trim().nfc().collect();
    let (tsquery, query_cut) = match fvoci_analyzer::analyze_query(&nfc) {
        Some(q) => (Some(q.tsquery()), q.is_cut()),
        None => (None, false),
    };
    let mut seen = HashSet::new();
    let mut needles = Vec::new();
    for word in nfc.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '"')) {
        let low = word.trim().to_lowercase();
        if low.chars().count() >= 2 && seen.insert(low.clone()) {
            needles.push(low);
        }
    }
    let analyzed_best = fvoci_analyzer::analyze(&nfc);
    for lex in analyzed_best.best.as_str().split_whitespace() {
        if lex != "-0" && lex.chars().count() >= 2 && seen.insert(lex.to_owned()) {
            needles.push(lex.to_owned());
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
        tsquery,
        query_cut,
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

fn scope_str(scope: PaperScope) -> &'static str {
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
    })
}

async fn run_page_fts(
    scope: &mut Scope<'_>,
    input: &PaperSearchInput<'_>,
    tsquery: &str,
    trgm_query: &str,
    fetch_limit: i64,
) -> Result<Vec<RawHit>, StoreError> {
    let mut sql = scope.sql("SELECT * FROM paper_search_pages_fts(");
    sql.bind(Id(input.caller_id))
        .push_bind(", ", Id(input.workspace_id))
        .push_bind(", ", scope_str(input.scope))
        .push_bind(", ", tsquery)
        .push_bind("::tsquery, ", trgm_query)
        .push_bind(", ", fetch_limit)
        .push("::integer)");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(decode_raw_hit)
        .collect()
}

async fn run_item_fts(
    scope: &mut Scope<'_>,
    input: &PaperSearchInput<'_>,
    tsquery: &str,
    trgm_query: &str,
    fetch_limit: i64,
) -> Result<Vec<RawHit>, StoreError> {
    let mut sql = scope.sql("SELECT * FROM paper_search_items_fts(");
    sql.bind(Id(input.caller_id))
        .push_bind(", ", Id(input.workspace_id))
        .push_bind(", ", scope_str(input.scope))
        .push_bind(", ", tsquery)
        .push_bind("::tsquery, ", trgm_query)
        .push_bind(", ", fetch_limit)
        .push("::integer)");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(decode_raw_hit)
        .collect()
}

async fn run_trgm_fallback(
    scope: &mut Scope<'_>,
    input: &PaperSearchInput<'_>,
    trgm_query: &str,
    fetch_limit: i64,
) -> Result<Vec<RawHit>, StoreError> {
    let like_pat = escape_ilike(trgm_query);
    let mut page_sql = scope.sql("SELECT * FROM paper_search_pages_trgm(");
    page_sql
        .bind(Id(input.caller_id))
        .push_bind(", ", Id(input.workspace_id))
        .push_bind(", ", scope_str(input.scope))
        .push_bind(", ", &like_pat)
        .push_bind(", ", trgm_query)
        .push_bind(", ", fetch_limit)
        .push("::integer)");
    let mut hits: Vec<RawHit> = scope
        .fetch_all(page_sql)
        .await?
        .iter()
        .map(decode_raw_hit)
        .collect::<Result<_, _>>()?;

    let mut item_sql = scope.sql("SELECT * FROM paper_search_items_trgm(");
    item_sql
        .bind(Id(input.caller_id))
        .push_bind(", ", Id(input.workspace_id))
        .push_bind(", ", scope_str(input.scope))
        .push_bind(", ", &like_pat)
        .push_bind(", ", trgm_query)
        .push_bind(", ", fetch_limit)
        .push("::integer)");
    hits.extend(
        scope
            .fetch_all(item_sql)
            .await?
            .iter()
            .map(decode_raw_hit)
            .collect::<Result<Vec<_>, _>>()?,
    );
    Ok(hits)
}

fn finalize_hits(raw_hits: Vec<RawHit>, needles: &[String], limit: usize) -> Vec<PaperSearchHit> {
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
/// the worker told them from the file's bytes.
async fn mark_piece_kinds(
    scope: &mut Scope<'_>,
    hits: &mut [PaperSearchHit],
) -> Result<(), StoreError> {
    let nodes: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.page_number.is_some())
        .filter_map(|hit| hit.dav_node_id.as_deref())
        .collect();
    if nodes.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql(
        "SELECT dav_node_id, piece_kind FROM library_ingest_jobs \
         WHERE piece_kind IS NOT NULL AND dav_node_id = ANY(",
    );
    sql.bind(Ids(&nodes)).push(")");
    let mut kinds = HashMap::new();
    for row in scope.fetch_all(sql).await? {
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
    Ok(())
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
    /// (`ts_rank_cd` primary + `pg_trgm` tie-breaker and fallback).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn search_papers(
        &self,
        input: &PaperSearchInput<'_>,
    ) -> Result<PaperSearchResult, StoreError> {
        let limit = if input.limit == 0 {
            PAPER_SEARCH_DEFAULT_LIMIT
        } else {
            input.limit.min(PAPER_SEARCH_MAX_LIMIT)
        };
        let prepared = prepare_query(input.query);
        if prepared.nfc.is_empty() {
            return Ok(PaperSearchResult {
                hits: Vec::new(),
                query_cut: false,
            });
        }
        let fetch_limit = i64::try_from(limit.saturating_mul(2)).unwrap_or(100);
        let hits = self
            .with_conn(async |scope| {
                let mut combined = Vec::new();
                if let Some(ref tsq) = prepared.tsquery {
                    combined
                        .extend(run_page_fts(scope, input, tsq, &prepared.nfc, fetch_limit).await?);
                    combined
                        .extend(run_item_fts(scope, input, tsq, &prepared.nfc, fetch_limit).await?);
                }
                if combined.len() < limit && prepared.nfc.chars().count() >= TRGM_MIN_QUERY_CHARS {
                    combined
                        .extend(run_trgm_fallback(scope, input, &prepared.nfc, fetch_limit).await?);
                }
                let mut hits = finalize_hits(combined, &prepared.needles, limit);
                mark_piece_kinds(scope, &mut hits).await?;
                Ok(hits)
            })
            .await?;
        Ok(PaperSearchResult {
            hits,
            query_cut: prepared.query_cut,
        })
    }
}
