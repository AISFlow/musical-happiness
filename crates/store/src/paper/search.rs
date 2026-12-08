//! PostgreSQL 18 paper search (`ts_rank_cd` primary + `pg_trgm` tie-breaker/fallback)
//! enforcing `org_wall` RLS and owner/workspace visibility.

use std::collections::HashSet;

use fvoci_model::dav::library_item::LibraryAuthor;
use fvoci_model::paper::{
    PAPER_SEARCH_DEFAULT_LIMIT, PAPER_SEARCH_MAX_LIMIT, PaperScope, PaperSearchHit,
    PaperVisibilityKind,
};
use unicode_normalization::UnicodeNormalization as _;

use super::snippet::extract_nfc_snippet;
use crate::Store;
use crate::db::{Id, Row, Scope, Sql};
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

fn push_page_visibility(sql: &mut Sql, caller_id: &str, workspace_id: &str, scope: PaperScope) {
    sql.push(" AND NOT n.is_metadata_hidden AND n.kind = 'resource' AND (");
    match scope {
        PaperScope::All => {
            sql.push_bind(
                "(li.item_key IS NOT NULL AND (li.owner_id = ",
                Id(caller_id),
            )
            .push_bind(
                " OR (li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            )
            .push("))) OR (li.item_key IS NULL AND (")
            .push_bind("(n.root_kind = 'personal' AND n.owner_id = ", Id(caller_id))
            .push_bind(
                " AND NOT EXISTS (SELECT 1 FROM library_items AS sh JOIN dav_nodes AS sn \
                 ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id WHERE sh.owner_id = ",
                Id(caller_id),
            )
            .push(" AND sn.blob_id = n.blob_id AND sn.id <> n.id))")
            .push_bind(
                " OR (n.root_kind = 'workspace' AND n.workspace_id = ",
                Id(workspace_id),
            )
            .push(")))");
        }
        PaperScope::Mine => {
            sql.push_bind("(li.item_key IS NOT NULL AND li.owner_id = ", Id(caller_id))
                .push(") OR (li.item_key IS NULL AND n.root_kind = 'personal' AND n.owner_id = ")
                .bind(Id(caller_id))
                .push_bind(
                    " AND NOT EXISTS (SELECT 1 FROM library_items AS sh JOIN dav_nodes AS sn \
                     ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id WHERE sh.owner_id = ",
                    Id(caller_id),
                )
                .push(" AND sn.blob_id = n.blob_id AND sn.id <> n.id))");
        }
        PaperScope::Shared => {
            sql.push_bind(
                "(li.item_key IS NOT NULL AND li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            )
            .push_bind(
                ") OR (li.item_key IS NULL AND n.root_kind = 'workspace' AND n.workspace_id = ",
                Id(workspace_id),
            )
            .push(")");
        }
    }
    sql.push(")");
}

fn push_item_visibility(sql: &mut Sql, caller_id: &str, workspace_id: &str, scope: PaperScope) {
    match scope {
        PaperScope::All => {
            sql.push_bind(" AND (li.owner_id = ", Id(caller_id))
                .push_bind(
                    " OR (li.visibility = 'workspace' AND li.workspace_id = ",
                    Id(workspace_id),
                )
                .push("))");
        }
        PaperScope::Mine => {
            sql.push_bind(" AND li.owner_id = ", Id(caller_id));
        }
        PaperScope::Shared => {
            sql.push_bind(
                " AND li.visibility = 'workspace' AND li.workspace_id = ",
                Id(workspace_id),
            );
        }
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
    let mut sql = scope.sql(
        "WITH matched AS MATERIALIZED (\
             SELECT org_id, dav_node_id, page_number, content_text, search_vector \
             FROM library_pages WHERE search_vector @@ ",
    );
    sql.bind(tsquery)
        .push(
            "::tsquery\
         ) \
         SELECT COALESCE(li.owner_id, n.owner_id), li.library_id, li.item_key, p.dav_node_id, \
         CASE WHEN li.item_key IS NOT NULL THEN li.visibility \
              WHEN n.root_kind = 'workspace' THEN 'workspace' ELSE 'owner' END, \
         COALESCE(NULLIF(li.title, ''), n.name), li.authors, li.year::bigint, li.doi, \
         li.venue, li.citekey, p.page_number::bigint, p.content_text, \
         (1.0 + ts_rank_cd('{0.1, 0.2, 0.4, 1.0}', p.search_vector, ",
        )
        .bind(tsquery)
        .push("::tsquery, 32)::double precision + 0.05 * word_similarity(")
        .bind(trgm_query)
        .push(
            ", left(p.content_text, 4096))::double precision) AS score \
             FROM matched AS p \
             JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
             LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id \
             WHERE true",
        );
    push_page_visibility(&mut sql, input.caller_id, input.workspace_id, input.scope);
    sql.push_bind(
        " ORDER BY score DESC, p.page_number ASC LIMIT ",
        fetch_limit,
    );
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
    let mut sql = scope.sql(
        "WITH matched AS MATERIALIZED (\
             SELECT org_id, owner_id, library_id, item_key, search_text, search_vector \
             FROM library_item_search WHERE search_vector @@ ",
    );
    sql.bind(tsquery)
        .push(
            "::tsquery\
         ) \
         SELECT li.owner_id, li.library_id, li.item_key, li.dav_node_id, li.visibility, \
         COALESCE(NULLIF(li.title, ''), li.citekey, li.item_key), li.authors, li.year::bigint, \
         li.doi, li.venue, li.citekey, NULL::bigint, s.search_text, \
         (1.0 + 1.15 * ts_rank_cd('{0.1, 0.2, 0.4, 1.0}', s.search_vector, ",
        )
        .bind(tsquery)
        .push("::tsquery, 32)::double precision + 0.05 * word_similarity(")
        .bind(trgm_query)
        .push(
            ", s.search_text)::double precision) AS score \
             FROM matched AS s \
             JOIN library_items AS li ON li.org_id = s.org_id AND li.owner_id = s.owner_id \
               AND li.library_id = s.library_id AND li.item_key = s.item_key \
             WHERE true",
        );
    push_item_visibility(&mut sql, input.caller_id, input.workspace_id, input.scope);
    sql.push_bind(
        " ORDER BY score DESC, li.updated_at DESC LIMIT ",
        fetch_limit,
    );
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
    let mut page_sql = scope.sql(
        "WITH matched AS MATERIALIZED (\
             SELECT org_id, dav_node_id, page_number, content_text \
             FROM library_pages WHERE content_text ILIKE ",
    );
    page_sql
        .bind(&like_pat)
        .push(
            ") \
             SELECT COALESCE(li.owner_id, n.owner_id), li.library_id, li.item_key, p.dav_node_id, \
             CASE WHEN li.item_key IS NOT NULL THEN li.visibility \
                  WHEN n.root_kind = 'workspace' THEN 'workspace' ELSE 'owner' END, \
             COALESCE(NULLIF(li.title, ''), n.name), li.authors, li.year::bigint, li.doi, \
             li.venue, li.citekey, p.page_number::bigint, p.content_text, \
             (0.25 * GREATEST(word_similarity(",
        )
        .bind(trgm_query)
        .push(
            ", left(p.content_text, 4096))::double precision, 0.01)) AS score \
             FROM matched AS p \
             JOIN dav_nodes AS n ON n.org_id = p.org_id AND n.id = p.dav_node_id \
             LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id \
             WHERE true",
        );
    push_page_visibility(
        &mut page_sql,
        input.caller_id,
        input.workspace_id,
        input.scope,
    );
    page_sql.push_bind(
        " ORDER BY score DESC, p.page_number ASC LIMIT ",
        fetch_limit,
    );
    let mut hits: Vec<RawHit> = scope
        .fetch_all(page_sql)
        .await?
        .iter()
        .map(decode_raw_hit)
        .collect::<Result<_, _>>()?;

    let mut item_sql = scope.sql(
        "WITH matched AS MATERIALIZED (\
             SELECT org_id, owner_id, library_id, item_key, search_text \
             FROM library_item_search WHERE search_text ILIKE ",
    );
    item_sql
        .bind(&like_pat)
        .push(
            ") \
             SELECT li.owner_id, li.library_id, li.item_key, li.dav_node_id, li.visibility, \
             COALESCE(NULLIF(li.title, ''), li.citekey, li.item_key), li.authors, li.year::bigint, \
             li.doi, li.venue, li.citekey, NULL::bigint, s.search_text, \
             (0.25 * GREATEST(word_similarity(",
        )
        .bind(trgm_query)
        .push(
            ", s.search_text)::double precision, 0.01)) AS score \
             FROM matched AS s \
             JOIN library_items AS li ON li.org_id = s.org_id AND li.owner_id = s.owner_id \
               AND li.library_id = s.library_id AND li.item_key = s.item_key \
             WHERE true",
        );
    push_item_visibility(
        &mut item_sql,
        input.caller_id,
        input.workspace_id,
        input.scope,
    );
    item_sql.push_bind(
        " ORDER BY score DESC, li.updated_at DESC LIMIT ",
        fetch_limit,
    );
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

impl Store {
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
        let raw_hits = self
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
                Ok(combined)
            })
            .await?;
        Ok(PaperSearchResult {
            hits: finalize_hits(raw_hits, &prepared.needles, limit),
            query_cut: prepared.query_cut,
        })
    }
}
