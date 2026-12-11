//! The searches by vectors: the blocks of a workspace nearest a query's vector
//! (`workspace_search_nearest`), the pages of the library nearest it
//! (`paper_search_pages_nearest`), and the papers like one (`paper_search_similar`), each
//! under the predicate of its lexical twin and by the search's time, of the vectors of
//! the organization's active model alone.
//!
//! The helpers read the HNSW index with `hnsw.iterative_scan = relaxed_order`: the scan
//! goes on past `hnsw.ef_search` (100) until enough rows pass the filter of the
//! organization, the workspace and what the asker reads, up to `hnsw.max_scan_tuples`
//! (20,000); the rows come nearly in order, and the helper orders them.

use std::sync::atomic::Ordering;
use std::time::Instant;

use fvoci_model::paper::{PAPER_SEARCH_MAX_LIMIT, PaperSearchHit};
use fvoci_model::search::embedding::{Embedding, ModelId};

use crate::Store;
use crate::db::{Id, Sql};
use crate::error::StoreError;
use crate::paper::search::{
    PaperSearchInput, decode_by, finalize_hits, mark_piece_kinds, prepare_query, scope_str,
};
use crate::search_text::{TextSearch, block_types, push_where};

/// The most papers like one that are answered.
pub const MAX_SIMILAR_PAPERS: usize = 10;

/// A query's vector, of the organization's active model.
#[derive(Debug, Clone, Copy)]
pub struct VectorQuery<'a> {
    /// The model that made it: the organization's active model.
    pub model: &'a ModelId,
    /// The vector.
    pub embedding: &'a Embedding,
}

/// What a search by vectors found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VectorFound<T> {
    /// What was found, the nearest first.
    Found(Vec<T>),
    /// The database did not finish in the time the search had, and was stopped.
    OutOfTime,
}

/// Adds `, <provider>, <model>, <vector>::halfvec(1024)`, as the helpers take them.
fn push_vector(sql: &mut Sql, vector: VectorQuery<'_>) {
    sql.push_bind(", ", vector.model.provider.as_str())
        .push_bind(", ", vector.model.model.as_str())
        .push_bind(", ", vector.embedding.to_sql_text())
        .push("::halfvec(1024)");
}

impl Store {
    /// Up to `limit` of the blocks of `search`'s workspace nearest `vector`, the nearest
    /// first: what `search` would find by its words, its containers, kinds and files the
    /// same (what was typed aside). Stopped at `by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails otherwise than by the time.
    pub async fn nearest_blocks(
        &self,
        search: &TextSearch<'_>,
        vector: VectorQuery<'_>,
        limit: i64,
        by: Instant,
    ) -> Result<VectorFound<String>, StoreError> {
        let types = block_types(search.kind);
        if types.is_empty() {
            return Ok(VectorFound::Found(Vec::new()));
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT block_id FROM workspace_search_nearest(");
            push_where(&mut sql, search, &types);
            push_vector(&mut sql, vector);
            sql.push_bind(", ", limit).push("::integer)");
            if Instant::now() < by {
                search.begun.store(true, Ordering::Release);
            }
            let Some(rows) = scope.fetch_all_by(sql, by).await? else {
                return Ok(VectorFound::OutOfTime);
            };
            rows.iter()
                .map(|row| row.id(0))
                .collect::<Result<Vec<_>, _>>()
                .map(VectorFound::Found)
        })
        .await
    }

    /// The pages of the library nearest `vector` that `input` would search, as
    /// [`Store::search_papers`] answers them (what was typed marked in their snippets),
    /// the nearest first. `None` if the database did not answer by `input.by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn nearest_pages(
        &self,
        input: &PaperSearchInput<'_>,
        vector: VectorQuery<'_>,
    ) -> Result<Option<Vec<PaperSearchHit>>, StoreError> {
        let limit = input.limit.clamp(1, PAPER_SEARCH_MAX_LIMIT);
        let needles = prepare_query(input.query).needles;
        let fetch = i64::try_from(limit.saturating_mul(2)).unwrap_or(100);
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT * FROM paper_search_pages_nearest(");
            sql.bind(Id(input.caller_id))
                .push_bind(", ", Id(input.workspace_id))
                .push_bind(", ", scope_str(input.scope));
            push_vector(&mut sql, vector);
            sql.push(", NULL").push_bind(", ", fetch).push("::integer)");
            let Some(raw) = decode_by(scope, sql, input.by).await? else {
                return Ok(None);
            };
            let mut hits = finalize_hits(raw, &needles, limit);
            let marked = mark_piece_kinds(scope, &mut hits, input.by).await?;
            Ok(marked.then_some(hits))
        })
        .await
    }

    /// Up to `limit` (at most [`MAX_SIMILAR_PAPERS`]) papers like the file of the
    /// library `dav_node_id`, the likest first, each at its nearest page: of those
    /// `caller_id` reads in `workspace_id`, by the vectors `model` already made, the
    /// paper itself and its copies aside. None where the caller does not read the
    /// paper, or it has no vector. `None` if the database did not answer by `by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn similar_papers(
        &self,
        caller_id: &str,
        workspace_id: &str,
        dav_node_id: &str,
        model: &ModelId,
        limit: usize,
        by: Instant,
    ) -> Result<Option<Vec<PaperSearchHit>>, StoreError> {
        let limit = limit.clamp(1, MAX_SIMILAR_PAPERS);
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT * FROM paper_search_similar(");
            sql.bind(Id(caller_id))
                .push_bind(", ", Id(workspace_id))
                .push_bind(", ", Id(dav_node_id))
                .push_bind(", ", model.provider.as_str())
                .push_bind(", ", model.model.as_str())
                .push_bind(", ", i64::try_from(limit).unwrap_or(10))
                .push("::integer)");
            let Some(raw) = decode_by(scope, sql, by).await? else {
                return Ok(None);
            };
            // One page a paper: the helper reads the papers like one so.
            let mut hits = finalize_hits(raw, &[], limit);
            let marked = mark_piece_kinds(scope, &mut hits, by).await?;
            Ok(marked.then_some(hits))
        })
        .await
    }

    /// Whether `dav_node_id` still has an embedding job queued for it and no `page_vectors`
    /// of `model` yet; `None` if the database did not answer by `by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`] on failure.
    pub async fn paper_seed_pending(
        &self,
        dav_node_id: &str,
        model: &ModelId,
        by: Instant,
    ) -> Result<Option<bool>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT EXISTS (SELECT 1 FROM embedding_jobs WHERE org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND dav_node_id = ", Id(dav_node_id))
                .push(
                    " AND dead_at IS NULL) AND NOT EXISTS \
                     (SELECT 1 FROM page_vectors WHERE org_id = ",
                )
                .bind(scope.org()?)
                .push_bind(" AND dav_node_id = ", Id(dav_node_id))
                .push_bind(" AND provider = ", model.provider.as_str())
                .push_bind(" AND model = ", model.model.as_str())
                .push_bind(" AND dimensions = ", i64::from(model.dimensions()))
                .push(")");
            let Some(rows) = scope.fetch_all_by(sql, by).await? else {
                return Ok(None);
            };
            rows.first()
                .map(|row| row.bool(0))
                .transpose()
                .map(|pending| Some(pending.unwrap_or(false)))
        })
        .await
    }
}
