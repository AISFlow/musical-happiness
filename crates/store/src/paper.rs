//! Wave 25B Paper RAG storage: page-level NFC text and `tsvector` search (`library_pages`),
//! bibliographic search index (`library_item_search`), durable extraction/reindex job queue
//! (`library_ingest_jobs`), owner/workspace visibility transitions, and card/wiki citations
//! with permission-filtered Lab Citation Backlinks (`paper_citations`).

pub(crate) mod body_citations;
pub mod citations;
pub mod citekeys;
pub mod items;
pub mod jobs;
pub mod listing;
pub mod pages;
pub mod search;
pub mod snippet;
pub mod visibility;

use fvoci_model::dav::library_item::{
    LibraryAuthor, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{DavNode, DavNodeKind};
use fvoci_model::new_id;
use fvoci_model::paper::{IngestStatus, SkipReason};
use unicode_normalization::UnicodeNormalization as _;

use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

pub use citations::NewPaperCitation;
pub use items::{BatchImportBibliographyResult, VisibleLibraryItemRow};
pub use jobs::{ClaimedIngestJob, IngestFailure, IngestJobKind, NodeIngestInfo, ReadPieces};
pub use listing::{ExportKey, ExportedItem, ItemToExport, LibraryToExport, MAX_EXPORT_ITEMS};
pub use pages::{PreparedPage, ReadPagesResult, StaleAnalyzerNode, prepare_pages_for_storage};
pub use search::{
    PaperPassage, PaperPassageQuery, PaperSearchInput, PaperSearchResult, PassageMatch,
};
pub use snippet::extract_nfc_snippet;
pub use visibility::BatchVisibilityResult;

/// Maximum UTF-8 bytes of a single document's text sent to `fvoci_analyzer::analyze`
/// so PostgreSQL's 1 MiB `tsvector` limit is never reached.
pub(crate) const MAX_ANALYZED_INPUT_BYTES: usize = 128 * 1024;

/// Maximum UTF-8 bytes of one lexeme string (`best` or `added`) passed to `to_tsvector`.
pub(crate) const MAX_LEXEMES_BYTES: usize = 256 * 1024;

/// Pre-analyzed bibliographic metadata ready to persist inside a `library_items` transaction
/// without running CPU-bound analysis while holding a database connection.
#[derive(Debug, Clone)]
pub(crate) struct AnalyzedMetadata {
    /// Original NFC concatenated metadata string for `pg_trgm` fallback and snippets.
    pub(crate) search_text: String,
    /// Best-reading lexemes weighted `'A'`.
    pub(crate) best_lexemes: String,
    /// Second-reading added noun lexemes weighted `'D'`.
    pub(crate) added_lexemes: String,
    /// Analyzer version that produced the lexemes.
    pub(crate) analyzer_version: i32,
}

/// Truncates `text` to at most `max_bytes` on a UTF-8 character boundary.
pub(crate) fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Truncates whitespace-separated lexemes to at most `max_bytes` at a token boundary so
/// `to_tsvector('simple', ...)` never receives a half-lexeme or oversized string.
pub(crate) fn truncate_lexemes(lexemes: &str, max_bytes: usize) -> String {
    if lexemes.len() <= max_bytes {
        return lexemes.to_owned();
    }
    let cut = truncate_utf8(lexemes, max_bytes);
    match cut.rfind(char::is_whitespace) {
        Some(pos) => cut[..pos].to_owned(),
        None => cut.to_owned(),
    }
}

/// Concatenates bibliographic metadata fields into one NFC text string and analyzes it
/// with [`fvoci_analyzer::analyze`]. Call BEFORE opening any database transaction.
#[must_use]
pub(crate) fn analyze_item_metadata(item: &UpsertLibraryItem) -> AnalyzedMetadata {
    analyze_metadata_fields(
        item.title.as_deref(),
        item.authors.as_deref(),
        item.venue.as_deref(),
        item.doi.as_deref(),
        item.citekey.as_deref(),
        item.year,
    )
}

/// The analysis of `item` once its key is settled as `key`: `None` where that is the key
/// it brought, which [`analyze_item_metadata`] analyzed before the transaction, else made
/// again with `key`: an item given another key, or one of its metadata, or keeping its
/// own. Its row of the search is found by the key it has.
#[must_use]
pub(crate) fn analyzed_again(
    item: &UpsertLibraryItem,
    key: Option<&str>,
) -> Option<AnalyzedMetadata> {
    let brought = item
        .citekey
        .as_deref()
        .map(str::trim)
        .filter(|brought| !brought.is_empty());
    (brought != key).then(|| {
        analyze_metadata_fields(
            item.title.as_deref(),
            item.authors.as_deref(),
            item.venue.as_deref(),
            item.doi.as_deref(),
            key,
            item.year,
        )
    })
}

/// Concatenates and analyzes raw bibliographic fields into an [`AnalyzedMetadata`] payload.
#[must_use]
pub(crate) fn analyze_metadata_fields(
    title: Option<&str>,
    authors: Option<&[LibraryAuthor]>,
    venue: Option<&str>,
    doi: Option<&str>,
    citekey: Option<&str>,
    year: Option<i32>,
) -> AnalyzedMetadata {
    let mut parts: Vec<String> = Vec::with_capacity(8);
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(t.nfc().collect());
    }
    if let Some(list) = authors {
        for a in list {
            if let Some(lit) = a
                .literal
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(lit.nfc().collect());
            } else {
                let given = a.given.as_deref().map_or_default(str::trim);
                let family = a.family.as_deref().map_or_default(str::trim);
                let combined = format!("{given} {family}");
                let trimmed = combined.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.nfc().collect());
                }
            }
        }
    }
    if let Some(v) = venue.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(v.nfc().collect());
    }
    if let Some(d) = doi.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(d.nfc().collect());
    }
    if let Some(c) = citekey.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(c.nfc().collect());
    }
    if let Some(y) = year {
        parts.push(y.to_string());
    }
    let search_text = truncate_utf8(&parts.join(" "), 32 * 1024).to_owned();
    let analyzed = fvoci_analyzer::analyze(truncate_utf8(&search_text, MAX_ANALYZED_INPUT_BYTES));
    AnalyzedMetadata {
        search_text,
        best_lexemes: truncate_lexemes(analyzed.best.as_str(), MAX_LEXEMES_BYTES),
        added_lexemes: truncate_lexemes(analyzed.added.as_str(), MAX_LEXEMES_BYTES),
        analyzer_version: fvoci_analyzer::ANALYZER_VERSION,
    }
}

/// Upserts the `library_item_search` row of `owner_id`'s item `item_key` of `library_id`
/// using pre-analyzed `meta` inside an open transaction: what every write of an item's
/// metadata does, the single upsert, the `.bib` import and the Zotero plugin's batch.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the upsert fails.
pub(crate) async fn upsert_item_search_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    (library_id, item_key): (ZoteroLibraryId, &ZoteroItemKey),
    meta: &AnalyzedMetadata,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO library_item_search \
         (owner_id, library_id, item_key, search_text, search_vector, analyzer_version, updated_at) \
         VALUES (",
    );
    sql.bind(Id(owner_id))
        .push_bind(", ", library_id.to_string())
        .push_bind(", ", item_key.as_str())
        .push_bind(", ", &meta.search_text)
        .push_bind(", setweight(to_tsvector('simple', ", &meta.best_lexemes)
        .push_bind(
            "), 'A') || setweight(to_tsvector('simple', ",
            &meta.added_lexemes,
        )
        .push_bind("), 'D'), ", i64::from(meta.analyzer_version))
        .push_bind(", ", Time(now))
        .push(
            ") ON CONFLICT (org_id, owner_id, library_id, item_key) DO UPDATE SET \
             search_text = EXCLUDED.search_text, \
             search_vector = EXCLUDED.search_vector, \
             analyzer_version = EXCLUDED.analyzer_version, \
             updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// Atomic hook called from `dav::put::swap_in_blob_in_tx` whenever a WebDAV resource is
/// created or overwritten (`previous.is_some()`).
pub(crate) async fn on_dav_resource_written_in_tx(
    scope: &mut Scope<'_>,
    node: &DavNode,
    previous: Option<&DavNode>,
) -> Result<(), StoreError> {
    let replaced = previous.is_some();
    if replaced {
        let mut del_pages = scope.sql("DELETE FROM library_pages WHERE dav_node_id = ");
        del_pages.bind(Id(&node.id));
        scope.execute(del_pages).await?;
    }
    if node.kind != DavNodeKind::Resource {
        return Ok(());
    }
    if !jobs::is_extractable_dav_resource(&node.name, &node.content_type) {
        if replaced {
            let mut del_job = scope.sql("DELETE FROM library_ingest_jobs WHERE dav_node_id = ");
            del_job.bind(Id(&node.id));
            scope.execute(del_job).await?;
        }
        return Ok(());
    }
    let now = scope.now_millis();
    let (status, skip_reason) = if node.size == 0 {
        (IngestStatus::Skipped, Some(SkipReason::EmptyFile))
    } else {
        (IngestStatus::Pending, None)
    };
    jobs::upsert_job_in_tx(
        scope,
        &node.id,
        &node.etag,
        IngestJobKind::Extract,
        status,
        skip_reason,
        now,
    )
    .await
}

/// Atomic hook called from `dav::copy_move::rebind_moved_in_tx` after a WebDAV `MOVE`.
pub(crate) async fn on_dav_moved_in_tx(
    scope: &mut Scope<'_>,
    source: &DavNode,
    dest_name: &str,
    new_etag: &str,
) -> Result<(), StoreError> {
    if source.kind != DavNodeKind::Resource {
        return Ok(());
    }
    if !jobs::is_extractable_dav_resource(dest_name, &source.content_type) {
        for stmt in [
            "DELETE FROM library_pages WHERE dav_node_id = ",
            "DELETE FROM library_ingest_jobs WHERE dav_node_id = ",
        ] {
            let mut del = scope.sql(stmt);
            del.bind(Id(&source.id));
            scope.execute(del).await?;
        }
        return Ok(());
    }
    let now = scope.now_millis();
    let mut upd_pages = scope.sql("UPDATE library_pages SET source_etag = ");
    upd_pages
        .bind(new_etag)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE dav_node_id = ", Id(&source.id));
    scope.execute(upd_pages).await?;

    let mut cur_job = scope.sql("SELECT status FROM library_ingest_jobs WHERE dav_node_id = ");
    cur_job.bind(Id(&source.id));
    let existing_status: Option<String> = scope.first(cur_job).await?;
    let source_was_extractable =
        jobs::is_extractable_dav_resource(&source.name, &source.content_type);
    match existing_status.as_deref() {
        Some("done" | "skipped" | "dead_letter") if source_was_extractable => {
            let mut upd_job = scope.sql("UPDATE library_ingest_jobs SET node_etag = ");
            upd_job
                .bind(new_etag)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE dav_node_id = ", Id(&source.id));
            scope.execute(upd_job).await?;
            Ok(())
        }
        Some("pending" | "running") => {
            let mut reset_job = scope.sql("UPDATE library_ingest_jobs SET node_etag = ");
            reset_job
                .bind(new_etag)
                .push_bind(
                    ", status = 'pending', leased_until = NULL, next_attempt_at = ",
                    Time(now),
                )
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE dav_node_id = ", Id(&source.id));
            scope.execute(reset_job).await?;
            Ok(())
        }
        _ => {
            let (status, skip_reason) = if source.size == 0 {
                (IngestStatus::Skipped, Some(SkipReason::EmptyFile))
            } else {
                (IngestStatus::Pending, None)
            };
            jobs::upsert_job_in_tx(
                scope,
                &source.id,
                new_etag,
                IngestJobKind::Extract,
                status,
                skip_reason,
                now,
            )
            .await
        }
    }
}

/// Atomic hook called from `dav::copy_move::copy_in_tx` after inserting copied `dav_nodes`
/// and `library_pages`: records a completed job when pages were copied, or enqueues a fresh
/// extraction job for every copied extractable resource that has no indexed pages yet.
pub(crate) async fn on_dav_copied_in_tx(
    scope: &mut Scope<'_>,
    copied_root_id: &str,
) -> Result<(), StoreError> {
    let sql = crate::dav::tree::subtree_sql(
        scope,
        &[copied_root_id],
        "SELECT d.id, d.name, d.content_type, d.size, d.etag, \
         (SELECT count(*)::bigint FROM library_pages AS p \
          WHERE p.org_id = d.org_id AND p.dav_node_id = d.id) \
         FROM tree AS t \
         JOIN dav_nodes AS d ON d.id = t.id \
         WHERE NOT t.in_cycle AND d.kind = 'resource' AND NOT d.is_metadata_hidden \
           AND (lower(d.content_type) = 'application/pdf' \
                OR lower(d.name) LIKE '%.pdf' \
                OR lower(d.name) LIKE '%.zip' \
                OR lower(d.name) LIKE '%.docx' \
                OR lower(d.name) LIKE '%.hwpx' \
                OR lower(d.name) LIKE '%.hwp')",
    );
    let rows = scope.fetch_all(sql).await?;
    if rows.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    for row in &rows {
        let (id, name, ct, size, etag, page_count) = (
            row.id(0)?,
            row.text(1)?,
            row.text(2)?,
            row.int(3)?,
            row.text(4)?,
            row.int(5)?,
        );
        if !jobs::is_extractable_dav_resource(&name, &ct) {
            continue;
        }
        if page_count > 0 {
            let mut ins = scope.sql(
                "INSERT INTO library_ingest_jobs \
                 (id, dav_node_id, node_etag, job_kind, status, attempts, max_attempts, \
                  next_attempt_at, leased_until, skip_reason, dead_letter_reason, page_count, \
                  created_at, updated_at) VALUES (",
            );
            ins.bind(Id(&new_id()))
                .push_bind(", ", Id(&id))
                .push_bind(", ", &etag)
                .push_bind(
                    ", 'extract', 'done', 0, ",
                    i64::from(jobs::DEFAULT_INGEST_MAX_ATTEMPTS),
                )
                .push_bind(", ", Time(now))
                .push_bind(", NULL, NULL, NULL, ", page_count)
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(") ON CONFLICT (org_id, dav_node_id) DO NOTHING");
            scope.execute(ins).await?;
        } else {
            let (status, skip_reason) = if size == 0 {
                (IngestStatus::Skipped, Some(SkipReason::EmptyFile))
            } else {
                (IngestStatus::Pending, None)
            };
            jobs::upsert_job_in_tx(
                scope,
                &id,
                &etag,
                IngestJobKind::Extract,
                status,
                skip_reason,
                now,
            )
            .await?;
        }
    }
    Ok(())
}

impl Store {
    /// Returns the trigrams PostgreSQL's `pg_trgm` extension produces for `sample`
    /// (`SELECT show_trgm($1)`). Used in clean-room verification that Hangul trigrams are
    /// non-empty under the cluster's UTF-8 collation (`show_trgm('보고서')`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn pg_trgm_trigrams(&self, sample: &str) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT unnest(show_trgm(");
            sql.bind(sample).push("))::text");
            scope.all(sql).await
        })
        .await
    }
}
