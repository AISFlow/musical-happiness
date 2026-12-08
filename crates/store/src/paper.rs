//! Wave 25B Paper RAG storage: page-level NFC text and `tsvector` search (`library_pages`),
//! bibliographic search index (`library_item_search`), durable extraction/reindex job queue
//! (`library_ingest_jobs`), owner/workspace visibility transitions, and card/wiki citations
//! with permission-filtered Lab Citation Backlinks (`paper_citations`).

pub mod citations;
pub mod items;
pub mod jobs;
pub mod pages;
pub mod search;
pub mod snippet;
pub mod visibility;

use fvoci_model::dav::library_item::{LibraryAuthor, LibraryItem, UpsertLibraryItem};
use unicode_normalization::UnicodeNormalization as _;

use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

pub use citations::NewPaperCitation;
pub use items::VisibleLibraryItemRow;
pub use jobs::{ClaimedIngestJob, IngestFailure, IngestJobKind, NodeIngestInfo};
pub use pages::{PreparedPage, ReadPagesResult, StaleAnalyzerNode, prepare_pages_for_storage};
pub use search::{PaperSearchInput, PaperSearchResult};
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

/// Upserts `library_item_search` for `stored` using pre-analyzed `meta` inside an open
/// transaction.
///
/// # Errors
///
/// Returns [`StoreError::Database`] if the upsert fails.
pub(crate) async fn upsert_item_search_in_tx(
    scope: &mut Scope<'_>,
    stored: &LibraryItem,
    meta: &AnalyzedMetadata,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql(
        "INSERT INTO library_item_search \
         (owner_id, library_id, item_key, search_text, search_vector, analyzer_version, updated_at) \
         VALUES (",
    );
    sql.bind(Id(&stored.owner_id))
        .push_bind(", ", stored.library_id.to_string())
        .push_bind(", ", stored.item_key.as_str())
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
