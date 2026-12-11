//! The exports of other apps that the import route reads in the format a member names,
//! registered in the hub: calendars and task managers (`29T`), trackers and Confluence
//! (`29R`), and note apps (`29S`). Each is a [`MigrationFormat`] of its own; its dry run
//! and its commit go through the import route's own converters ([`App::stage_export`]),
//! so that a file takes the same path and bounds here as there.
//!
//! Which export a file is, the hub tells only where nothing else it takes looks the same
//! ([`super::sniff`]). A task manager's or a tracker's CSV or JSON, Apple Notes and Roam
//! look like a spreadsheet, a Trello board or a vault: the member names their format
//! (`format` of the inspection and of the commit). Day One goes into a diary of the
//! member's own space only, and is refused here as the import route refuses it.

use std::collections::HashSet;
use std::path::Path;

use fvoci_model::ContainerKind;

use super::authors::apply_staged_authors;
use super::commit::{CommitJob, filter_duplicate_staged};
use super::inspect::{RawInspection, summarize_staged};
use super::registry::MigrationFormat;
use super::wire::MigrationSummary;
use crate::app::App;
use crate::app::import::ImportOptions;
use crate::app::import::summary::{BundleLimits, ImportFormat};
use crate::error::AppError;

impl MigrationFormat {
    /// The format of the import route this is, for the exports of other apps.
    #[must_use]
    pub const fn import_format(self) -> Option<ImportFormat> {
        Some(match self {
            Self::Ics => ImportFormat::Ics,
            Self::Todoist => ImportFormat::Todoist,
            Self::Ticktick => ImportFormat::Ticktick,
            Self::MsTodo => ImportFormat::MsTodo,
            Self::Dayone => ImportFormat::Dayone,
            Self::Confluence => ImportFormat::Confluence,
            Self::Jira => ImportFormat::Jira,
            Self::Linear => ImportFormat::Linear,
            Self::Github => ImportFormat::Github,
            Self::Asana => ImportFormat::Asana,
            Self::Evernote => ImportFormat::Evernote,
            Self::Keep => ImportFormat::Keep,
            Self::Bear => ImportFormat::Bear,
            Self::AppleNotes => ImportFormat::AppleNotes,
            Self::Logseq => ImportFormat::Logseq,
            Self::Roam => ImportFormat::Roam,
            Self::Fvoci
            | Self::Notion
            | Self::Obsidian
            | Self::Trello
            | Self::Document
            | Self::Spreadsheet
            | Self::Anki
            | Self::Bibliography
            | Self::CommonCartridge => return None,
        })
    }
}

/// Refuses a file the hub took for `detected` when the member named another format.
pub(super) fn check_requested(
    requested: Option<MigrationFormat>,
    detected: MigrationFormat,
) -> Result<(), AppError> {
    match requested {
        Some(requested) if requested != detected => Err(AppError::bad_request(format_args!(
            "the file is read as {detected}, not as {requested}"
        ))
        .with_field("format")),
        _ => Ok(()),
    }
}

/// The dry run of the export at `path`, uploaded as `file_name`, as `format`: what its
/// commit would store, nothing of it stored.
pub(super) async fn inspect_export(
    app: &App,
    path: &Path,
    file_name: &str,
    format: MigrationFormat,
    (caller_id, workspace_id): (&str, &str),
) -> Result<RawInspection, AppError> {
    let import = import_of(format)?;
    let size = tokio::fs::metadata(path)
        .await
        .map_err(|e| AppError::internal(format_args!("cannot stat migration file: {e}")))?
        .len();
    import.validate_upload(file_name, i64::try_from(size).unwrap_or(i64::MAX))?;
    let (options, limits) = bounds(app, workspace_id, caller_id).await?;
    let export = app
        .stage_export(path, file_name, import, &options, limits)
        .await?;
    let staged = &export.staged;
    let (target_modules, estimated_items, attachment_count, warnings) = summarize_staged(staged);
    Ok(RawInspection {
        format,
        source_product: format.descriptor().source_product.to_owned(),
        target_modules,
        estimated_items,
        attachment_count,
        raw_authors: staged.authors.authors.clone(),
        warnings,
    })
}

/// The commit of the export of `job` as `format`, its authors mapped and, when the
/// member asked, what the workspace holds already left out.
pub(super) async fn commit_export(
    app: &App,
    job: &CommitJob,
    format: MigrationFormat,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    let import = import_of(format)?;
    import.validate_upload(&job.upload.name, job.upload.size)?;
    let (options, limits) = bounds(app, &job.workspace_id, &job.user_id).await?;
    let mut export = app
        .stage_export(
            &job.archive_path,
            &job.upload.name,
            import,
            &options,
            limits,
        )
        .await?;
    apply_staged_authors(&mut export.staged, &job.author_map);
    let staged = &mut export.staged;
    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);
    let product = format.descriptor().source_product.to_owned();
    let summary = app.commit_staged_export(export, &options).await?;
    Ok((MigrationSummary::from_import(format, summary), product))
}

fn import_of(format: MigrationFormat) -> Result<ImportFormat, AppError> {
    format
        .import_format()
        .ok_or_else(|| AppError::internal(format_args!("{format} is no other app's export")))
}

/// The options and limits of an import into `workspace_id` by `user_id`, as the import
/// route sets them: the importer may import there, and no file is past the
/// organization's largest.
async fn bounds(
    app: &App,
    workspace_id: &str,
    user_id: &str,
) -> Result<(ImportOptions, BundleLimits), AppError> {
    app.require_import_workspace(workspace_id, user_id).await?;
    let largest = app.file_limits().await?.largest_file;
    let options = ImportOptions {
        workspace_id: workspace_id.to_owned(),
        modified_by: user_id.to_owned(),
        page_limits: app.limits().pages,
        ..ImportOptions::default()
    };
    Ok((options, BundleLimits::for_largest_file(largest)))
}
