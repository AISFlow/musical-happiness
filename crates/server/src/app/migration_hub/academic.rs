//! The academic formats of the hub (`29V`): a bibliography (EndNote XML or `.enw`,
//! BibTeX, RIS) into the importer's paper library, an Anki deck into the importer's own
//! FSRS cards ([`anki`]), and a Common Cartridge into a course ([`cartridge`]).
//!
//! A bibliography and a deck stay the importer's own: library items are kept private
//! to their owner, and flashcards are a learner's alone. Nothing of them leaves the
//! server: no broadcast, webhook, search index or AI is told of them.

mod anki;
mod cartridge;
#[cfg(test)]
pub(crate) use anki::stage_media_for_test;

use std::io::Read as _;
use std::path::Path;

use fvoci_model::paper::{BibliographyFormat, MAX_ENDNOTE_XML_BYTES, PaperVisibilityKind};

pub(super) use self::anki::{commit_anki, inspect_anki};
pub(super) use self::cartridge::{commit_cartridge, inspect_cartridge};
use super::commit::CommitJob;
use super::inspect::RawInspection;
use super::registry::{MigrationFormat, MigrationTargetModule};
use super::sniff::{lowercase_extension, read_bounded_file_with_413};
use super::wire::MigrationSummary;
use crate::app::App;
use crate::app::import::archive::open_import_file;
use crate::app::import::bibliography::{
    ReadBibliography, bibliography_product, read_bibliography, sniff_bibliography,
};
use crate::app::import::summary::{BundleLimits, ImportSummary, ImportWarning, ImportWarningCode};
use crate::error::AppError;

/// How much of a file is read to tell which bibliography it is.
const SNIFF_HEAD_BYTES: u64 = 4096;

/// The largest one file of a deck or a cartridge may be while the bundle is scanned.
const SCAN_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// The bounds a deck or a cartridge is scanned with: those of `limits`, but one file may
/// be as large as [`SCAN_FILE_BYTES`] while the bundle is scanned, so that a file larger
/// than the organization's largest is left out and counted when the deck or the course
/// is made, rather than refusing the whole bundle. The bundle's total, its entries and
/// its compression ratio stay bounded as they are.
pub(super) fn scan_limits(limits: &BundleLimits) -> BundleLimits {
    BundleLimits {
        max_file_bytes: limits.max_file_bytes.max(SCAN_FILE_BYTES),
        ..*limits
    }
}

/// Which bibliography the file at `path`, named with extension `ext`, is, by its name
/// and first bytes; `None` for a file of another kind (a `.json`, a `.csv`, a ZIP).
///
/// # Errors
///
/// Returns 500 if the file cannot be read.
pub(super) async fn sniff_bibliography_file(
    path: &Path,
    ext: Option<&str>,
) -> Result<Option<BibliographyFormat>, AppError> {
    if matches!(ext, Some("json" | "csv" | "tsv" | "xlsx" | "zip" | "fvoci")) {
        return Ok(None);
    }
    let path = path.to_owned();
    let ext = ext.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let file = open_import_file(&path, "cannot open migration file")?;
        let mut head = Vec::new();
        file.take(SNIFF_HEAD_BYTES)
            .read_to_end(&mut head)
            .map_err(|e| AppError::internal(format_args!("cannot read migration head: {e}")))?;
        Ok(sniff_bibliography(&head, ext.as_deref()))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("bibliography sniff worker failed: {e}")))?
}

async fn read_bibliography_file(
    path: &Path,
    format: Option<BibliographyFormat>,
) -> Result<ReadBibliography, AppError> {
    let most = format.map_or(MAX_ENDNOTE_XML_BYTES, BibliographyFormat::max_bytes);
    let bytes = read_bounded_file_with_413(path, u64::try_from(most).unwrap_or(u64::MAX)).await?;
    tokio::task::spawn_blocking(move || read_bibliography(&bytes, format))
        .await
        .map_err(|e| AppError::internal(format_args!("bibliography read worker failed: {e}")))?
}

/// The notices of what a bibliography's records had that the library keeps no field of.
fn left_out_notices(read: &ReadBibliography) -> ImportSummary {
    let mut notices = ImportSummary::default();
    if read.abstracts_left_out > 0 {
        notices.push_warning(
            ImportWarningCode::ContentTruncated,
            format!("{} abstracts", read.abstracts_left_out),
            "the library keeps no abstract: the records are added without theirs",
        );
    }
    if read.keywords_left_out > 0 {
        notices.push_warning(
            ImportWarningCode::ContentTruncated,
            format!("{} records with keywords", read.keywords_left_out),
            "the library keeps no keywords: the records are added without theirs",
        );
    }
    notices
}

/// The dry run of a bibliography: its records counted, nothing stored.
pub(super) async fn inspect_bibliography(
    path: &Path,
    format: BibliographyFormat,
) -> Result<RawInspection, AppError> {
    let read = read_bibliography_file(path, Some(format)).await?;
    let warnings: Vec<ImportWarning> = left_out_notices(&read).warnings;
    Ok(RawInspection {
        format: MigrationFormat::Bibliography,
        source_product: bibliography_product(read.format).to_owned(),
        target_modules: vec![MigrationTargetModule::Library],
        estimated_items: read.entries.len(),
        attachment_count: 0,
        raw_authors: Vec::new(),
        warnings,
    })
}

/// Adds a bibliography's records to the importer's library, private to them, in one
/// transaction: a record whose DOI or citekey the library has already brings that item
/// up to date instead of adding another.
pub(super) async fn commit_bibliography(
    app: &App,
    job: &CommitJob,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let ext = lowercase_extension(&job.upload.name);
    let format = sniff_bibliography_file(&job.archive_path, ext.as_deref()).await?;
    let read = read_bibliography_file(&job.archive_path, format).await?;
    let batch = app
        .store()
        .batch_import_bibliography_items(
            &job.user_id,
            &job.workspace_id,
            PaperVisibilityKind::Owner,
            &read.entries,
        )
        .await?;
    let mut summary = MigrationSummary::new(MigrationFormat::Bibliography);
    let added = batch.imported.saturating_add(batch.updated);
    summary.imported.references = usize::try_from(added).unwrap_or(usize::MAX);
    if batch.updated > 0 {
        summary.push_warning(
            ImportWarningCode::UnsupportedEntrySkipped,
            format!("{} records", batch.updated),
            "already in the library by DOI or citekey: brought up to date, not added again",
        );
    }
    if batch.skipped > 0 {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            format!("{} records", batch.skipped),
            "named no title, DOI or citekey",
        );
    }
    if batch.left_shared > 0 {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            format!("{} records", batch.left_shared),
            "you share these in a workspace: left as they are, not merged with this private import",
        );
    }
    for notice in left_out_notices(&read).warnings {
        summary.push_warning(notice.code, notice.item, notice.reason);
    }
    Ok((summary, bibliography_product(read.format).to_owned()))
}
