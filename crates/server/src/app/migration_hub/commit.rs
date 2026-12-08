//! Atomic author-mapped commit pipeline (`POST /w/{workspaceId}/migrations/commit`).
//!
//! Validates workspace permissions and `authorMap` behind `org_wall`, delegates to the
//! existing native, staged (`Trello` / `Notion` / `Obsidian`), document (`.hwp`/`.hwpx`/
//! `.docx`), and spreadsheet (`.xlsx`/`.csv`/`.tsv`) import pipelines, and returns
//! `ImportSummary` plus direct 1-click container routes for the Soft-Landing Launchpad.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use fvoci_model::{CleanFilename, ContainerKind, ContainerKinds, Upload, WorkspaceRole};
use unicode_normalization::UnicodeNormalization as _;

use super::authors::{apply_bundle_authors, apply_trello_authors};
use super::authors_scan::{scan_bundle_authors, scan_trello_authors};
use super::commit_files::{commit_document, commit_spreadsheet};
use super::inspect::{
    BundleNesting, detect_markdown_bundle_format, lowercase_extension, read_file_header,
    starts_with_json_object,
};
use super::registry::{
    CommitMigrationResponse, CreatedMigrationContainer, MigrationFormat, container_route_path,
};
use crate::app::import::ImportOptions;
use crate::app::import::archive::{entry_name, open_archive};
use crate::app::import::bundle::{SafeBundle, read_bounded_file};
use crate::app::import::native_stream::scan_native_board;
use crate::app::import::staged::StagedContainer;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode};
use crate::app::{App, Slot};
use crate::error::AppError;

/// Prepared execution context passed into the tracked background commit task.
pub(super) struct CommitJob {
    pub(super) upload: Upload,
    pub(super) archive_path: std::path::PathBuf,
    pub(super) requested_format: Option<MigrationFormat>,
    pub(super) author_map: HashMap<String, String>,
    pub(super) skip_duplicates: bool,
    pub(super) workspace_id: String,
    pub(super) user_id: String,
    pub(super) role: WorkspaceRole,
    pub(super) accept_language: Option<String>,
    pub(super) slot: Option<Slot>,
}

/// Runs the migration commit job and always cleans up the TUS `Import` upload row and
/// staged file afterward.
pub(super) async fn execute_commit_job(
    app: &App,
    job: CommitJob,
) -> Result<CommitMigrationResponse, AppError> {
    let upload = job.upload.clone();
    let outcome = run_commit_pipeline(app, job).await;
    app.finish_import_upload(&upload).await;
    outcome
}

async fn run_commit_pipeline(
    app: &App,
    mut job: CommitJob,
) -> Result<CommitMigrationResponse, AppError> {
    CleanFilename::parse(&job.upload.name)
        .map_err(|unfit| AppError::bad_request(format_args!("the uploaded filename {unfit}")))?;
    if job.upload.size <= 0 {
        return Err(AppError::bad_request("cannot import an empty file"));
    }

    let format = match job.requested_format {
        Some(explicit) => explicit,
        None => sniff_commit_format(app, &job.archive_path, &job.upload.name).await?,
    };
    let existing = if job.skip_duplicates {
        load_existing_container_keys(app, &job.user_id, &job.workspace_id, job.role).await?
    } else {
        HashSet::new()
    };

    let (summary, source_product) = match format {
        MigrationFormat::Fvoci => commit_fvoci(app, &job, &existing).await?,
        MigrationFormat::Trello => commit_trello(app, &job, &existing).await?,
        MigrationFormat::Notion | MigrationFormat::Obsidian => {
            commit_bundle(app, &job, format, &existing).await?
        }
        MigrationFormat::Document => commit_document(app, &job, &existing).await?,
        MigrationFormat::Spreadsheet => {
            // `import_spreadsheet_board` acquires its own per-user import slot.
            drop(job.slot.take());
            commit_spreadsheet(app, &job, &existing).await?
        }
    };

    let created_containers =
        load_created_containers(app, &job.workspace_id, &summary.container_ids).await?;
    Ok(CommitMigrationResponse {
        summary,
        created_containers,
        detected_format: format,
        source_product,
        concept_bridge_key: format.descriptor().concept_bridge_key,
    })
}

async fn sniff_commit_format(
    app: &App,
    path: &Path,
    file_name: &str,
) -> Result<MigrationFormat, AppError> {
    let (_, magic) = read_file_header(path).await?;
    let ext = lowercase_extension(file_name);
    if matches!(ext.as_deref(), Some("hwp" | "hwpx" | "docx"))
        || magic.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1")
    {
        return Ok(MigrationFormat::Document);
    }
    if magic.starts_with(b"PK") {
        let zip = open_archive(path).await?;
        let mut nesting = BundleNesting::Flat;
        for idx in 0..zip.len() {
            let (dir, name) = entry_name(&zip, idx)?;
            if dir == "." && name == "version.json" {
                return Ok(MigrationFormat::Fvoci);
            }
            if (dir == "word" && name == "document.xml")
                || (dir == "Contents" && (name == "section0.xml" || name == "header.xml"))
            {
                return Ok(MigrationFormat::Document);
            }
            if dir == "xl" && name == "workbook.xml" {
                return Ok(MigrationFormat::Spreadsheet);
            }
            if lowercase_extension(&name).as_deref() == Some("zip") {
                nesting = BundleNesting::HasNestedZip;
            }
        }
        let largest = app.file_limits().await?.largest_file;
        let bundle = SafeBundle::open(
            path,
            &app.config().tmp_dir(),
            BundleLimits::for_largest_file(largest),
        )
        .await?;
        return Ok(detect_markdown_bundle_format(&bundle, nesting));
    }
    if matches!(ext.as_deref(), Some("xlsx" | "csv" | "tsv")) {
        return Ok(MigrationFormat::Spreadsheet);
    }
    if ext.as_deref() == Some("json") || starts_with_json_object(&magic) {
        return Ok(MigrationFormat::Trello);
    }
    Err(AppError::bad_request("unsupported migration file format"))
}

async fn commit_fvoci(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(ImportSummary, String), AppError> {
    ImportFormat::Fvoci.validate_upload(&job.upload.name, job.upload.size)?;
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        author_map: Arc::new(job.author_map.clone()),
    };

    if job.skip_duplicates && !existing.is_empty() {
        let zip = open_archive(&job.archive_path).await?;
        let mut all_planned = Vec::new();
        for idx in 0..zip.len() {
            let (dir, filename) = entry_name(&zip, idx)?;
            if filename == "container.jsonl" {
                let scanned = scan_native_board(&zip, idx, dir, &options).await?;
                all_planned.extend(scanned.containers);
            }
        }
        if !all_planned.is_empty()
            && all_planned
                .iter()
                .all(|c| existing.contains(&(c.kind, normalize_dup_title(&c.title))))
        {
            let mut skipped = ImportSummary::new(ImportFormat::Fvoci);
            for c in all_planned {
                skipped.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    &c.title,
                    "skipped duplicate container with matching title in this workspace",
                );
            }
            return Ok((
                skipped,
                MigrationFormat::Fvoci
                    .descriptor()
                    .source_product
                    .to_owned(),
            ));
        }
    }

    let summary = app
        .import_native_summary(&job.archive_path, &options)
        .await?;
    Ok((
        summary,
        MigrationFormat::Fvoci
            .descriptor()
            .source_product
            .to_owned(),
    ))
}

async fn commit_trello(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(ImportSummary, String), AppError> {
    ImportFormat::Trello.validate_upload(&job.upload.name, job.upload.size)?;
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let bytes = read_bounded_file(&job.archive_path, limits.max_trello_json_bytes).await?;
    let author_map = job.author_map.clone();
    let mut staged = tokio::task::spawn_blocking(move || {
        let mut staged = crate::app::import::trello::convert_trello_bytes(&bytes, &limits)?;
        let authors = scan_trello_authors(&bytes, &limits)?;
        apply_trello_authors(&mut staged, &authors, &author_map);
        Ok::<_, AppError>(staged)
    })
    .await
    .map_err(|e| AppError::internal(format_args!("trello commit worker failed: {e}")))??;

    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);
    let product = MigrationFormat::Trello
        .descriptor()
        .source_product
        .to_owned();
    if staged.containers.is_empty() {
        return Ok((staged.summary, product));
    }
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        author_map: Arc::default(),
    };
    let summary = app
        .commit_staged_archive(staged, None, &options, &limits)
        .await?;
    Ok((summary, product))
}

async fn commit_bundle(
    app: &App,
    job: &CommitJob,
    format: MigrationFormat,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(ImportSummary, String), AppError> {
    ImportFormat::Notion.validate_upload(&job.upload.name, job.upload.size)?;
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let bundle = SafeBundle::open(&job.archive_path, &app.config().tmp_dir(), limits).await?;
    let mut staged =
        crate::app::import::notion::convert_notion_bundle(&bundle, &limits, app.limits().pages)
            .await?;
    if format == MigrationFormat::Obsidian {
        rename_default_obsidian_wiki(&mut staged.containers, &job.upload.name);
    }
    let author_index = scan_bundle_authors(&bundle, &limits).await?;
    apply_bundle_authors(&mut staged, &author_index, &job.author_map);
    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);

    let product = format.descriptor().source_product.to_owned();
    if staged.containers.is_empty() {
        return Ok((staged.summary, product));
    }
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        author_map: Arc::default(),
    };
    let summary = app
        .commit_staged_archive(staged, Some(&bundle), &options, &limits)
        .await?;
    Ok((summary, product))
}

fn rename_default_obsidian_wiki(containers: &mut [StagedContainer], upload_name: &str) {
    let stem = upload_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(upload_name);
    let clean_stem = stem
        .rsplit_once('.')
        .map_or(stem, |(head, _)| head)
        .trim()
        .nfc()
        .collect::<String>();
    let fallback = if clean_stem.is_empty() {
        "Obsidian Vault"
    } else {
        clean_stem.as_str()
    };
    for item in containers {
        if item.container.kind == ContainerKind::Wiki && item.container.title == "Notion Import" {
            fallback.clone_into(&mut item.container.title);
        }
    }
}

fn filter_duplicate_staged(
    containers: &mut Vec<StagedContainer>,
    summary: &mut ImportSummary,
    existing: &HashSet<(ContainerKind, String)>,
) {
    if existing.is_empty() {
        return;
    }
    containers.retain(|item| {
        let key = (
            item.container.kind,
            normalize_dup_title(&item.container.title),
        );
        if existing.contains(&key) {
            summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &item.container.title,
                "skipped duplicate container with matching title in this workspace",
            );
            false
        } else {
            true
        }
    });
}

async fn load_existing_container_keys(
    app: &App,
    user_id: &str,
    workspace_id: &str,
    role: WorkspaceRole,
) -> Result<HashSet<(ContainerKind, String)>, AppError> {
    let every = app.clone().reaching(ContainerKinds::EVERY);
    let containers = every
        .readable_workspace_containers(user_id, workspace_id, role)
        .await?;
    Ok(containers
        .into_iter()
        .map(|c| (c.kind, normalize_dup_title(&c.title)))
        .collect())
}

pub(super) fn normalize_dup_title(title: &str) -> String {
    title.trim().nfc().flat_map(char::to_lowercase).collect()
}

async fn load_created_containers(
    app: &App,
    workspace_id: &str,
    container_ids: &[String],
) -> Result<Vec<CreatedMigrationContainer>, AppError> {
    let mut created = Vec::with_capacity(container_ids.len());
    for cid in container_ids {
        let container = app.store().get_container(cid).await?;
        let path = container_route_path(workspace_id, container.kind, &container.id);
        created.push(CreatedMigrationContainer {
            id: container.id,
            kind: container.kind,
            title: container.title,
            path,
        });
    }
    Ok(created)
}
