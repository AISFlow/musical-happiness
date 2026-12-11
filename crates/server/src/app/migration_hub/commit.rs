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

use super::authors::apply_staged_authors;
use super::commit_files::{commit_document, commit_spreadsheet};
use super::inspect::{convert_markdown_bundle, detect_markdown_bundle_format};
use super::left_out::unlink_left_out;
use super::registry::{MigrationFormat, container_route_path};
use super::sniff::{
    ZipKind, classify_zip, export_of_file, lowercase_extension, read_file_header,
    starts_with_json_object,
};
use super::wire::{CommitMigrationResponse, CreatedMigrationContainer, MigrationSummary};
use super::{academic, exports};
use crate::app::import::ImportOptions;
use crate::app::import::archive::open_archive;
use crate::app::import::bundle::{SafeBundle, read_bounded_file};
use crate::app::import::staged::{FileOrigin, StagedContainer};
use crate::app::import::staged_authors::normalize_dup_title;
use crate::app::import::summary::{BundleLimits, ImportSummary, ImportWarningCode};
use crate::app::{App, Slot};
use crate::error::AppError;

/// Prepared execution context passed into the tracked background commit task.
pub(super) struct CommitJob {
    pub(super) upload: Upload,
    pub(super) archive_path: std::path::PathBuf,
    pub(super) requested_format: Option<MigrationFormat>,
    pub(super) author_map: HashMap<String, String>,
    pub(super) skip_duplicates: bool,
    pub(super) keep_scheduling: bool,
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

    let (format, preopened_bundle) = if let Some(explicit) = job.requested_format {
        (explicit, None)
    } else {
        let sniffed = sniff_commit_format(app, &job.archive_path, &job.upload.name).await?;
        (sniffed.format, sniffed.bundle)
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
            commit_bundle(app, &job, format, preopened_bundle, &existing).await?
        }
        MigrationFormat::Document => commit_document(app, &job, &existing).await?,
        MigrationFormat::Spreadsheet => {
            let slot = job
                .slot
                .take()
                .ok_or_else(|| AppError::internal("migration commit slot missing"))?;
            commit_spreadsheet(app, &job, slot, &existing).await?
        }
        MigrationFormat::Bibliography => academic::commit_bibliography(app, &job).await?,
        MigrationFormat::Anki => academic::commit_anki(app, &job).await?,
        MigrationFormat::CommonCartridge => {
            academic::commit_cartridge(app, &job, &existing).await?
        }
        MigrationFormat::Ics
        | MigrationFormat::Todoist
        | MigrationFormat::Ticktick
        | MigrationFormat::MsTodo
        | MigrationFormat::Dayone
        | MigrationFormat::Confluence
        | MigrationFormat::Jira
        | MigrationFormat::Linear
        | MigrationFormat::Github
        | MigrationFormat::Asana
        | MigrationFormat::Evernote
        | MigrationFormat::Keep
        | MigrationFormat::Bear
        | MigrationFormat::AppleNotes
        | MigrationFormat::Logseq
        | MigrationFormat::Roam => exports::commit_export(app, &job, format, &existing).await?,
    };

    let created_containers =
        load_created_containers(app, &job.workspace_id, &summary.container_ids).await;
    Ok(CommitMigrationResponse {
        summary,
        created_containers,
        detected_format: format,
        source_product,
        concept_bridge_key: format.descriptor().concept_bridge_key,
    })
}

struct SniffedCommit {
    format: MigrationFormat,
    bundle: Option<SafeBundle>,
}

async fn sniff_commit_format(
    app: &App,
    path: &Path,
    file_name: &str,
) -> Result<SniffedCommit, AppError> {
    let (_, magic) = read_file_header(path).await?;
    let ext = lowercase_extension(file_name);
    if matches!(ext.as_deref(), Some("hwp" | "hwpx" | "docx"))
        || magic.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1")
    {
        return Ok(SniffedCommit {
            format: MigrationFormat::Document,
            bundle: None,
        });
    }
    if let Some(format) = export_of_file(ext.as_deref(), &magic) {
        return Ok(SniffedCommit {
            format,
            bundle: None,
        });
    }
    if magic.starts_with(b"PK") {
        let zip = open_archive(path).await?;
        return match classify_zip(&zip)? {
            ZipKind::NativeFvoci => Ok(SniffedCommit {
                format: MigrationFormat::Fvoci,
                bundle: None,
            }),
            ZipKind::OfficeDocument => Ok(SniffedCommit {
                format: MigrationFormat::Document,
                bundle: None,
            }),
            ZipKind::Xlsx => Ok(SniffedCommit {
                format: MigrationFormat::Spreadsheet,
                bundle: None,
            }),
            ZipKind::Anki => Ok(SniffedCommit {
                format: MigrationFormat::Anki,
                bundle: None,
            }),
            ZipKind::CommonCartridge => Ok(SniffedCommit {
                format: MigrationFormat::CommonCartridge,
                bundle: None,
            }),
            ZipKind::Export(format) => Ok(SniffedCommit {
                format,
                bundle: None,
            }),
            ZipKind::ExternalBundle(nesting) => {
                let largest = app.file_limits().await?.largest_file;
                let bundle = SafeBundle::open(
                    path,
                    &app.config().tmp_dir(),
                    BundleLimits::for_largest_file(largest),
                )
                .await?;
                let format = detect_markdown_bundle_format(&bundle, nesting);
                Ok(SniffedCommit {
                    format,
                    bundle: Some(bundle),
                })
            }
        };
    }
    if matches!(ext.as_deref(), Some("xlsx" | "csv" | "tsv")) {
        return Ok(SniffedCommit {
            format: MigrationFormat::Spreadsheet,
            bundle: None,
        });
    }
    if academic::sniff_bibliography_file(path, ext.as_deref())
        .await?
        .is_some()
    {
        return Ok(SniffedCommit {
            format: MigrationFormat::Bibliography,
            bundle: None,
        });
    }
    if ext.as_deref() == Some("json") || starts_with_json_object(&magic) {
        return Ok(SniffedCommit {
            format: MigrationFormat::Trello,
            bundle: None,
        });
    }
    Err(AppError::bad_request("unsupported migration file format"))
}

async fn commit_fvoci(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        author_map: Arc::new(job.author_map.clone()),
        skip_existing: if job.skip_duplicates {
            Arc::new(existing.clone())
        } else {
            Arc::default()
        },
    };

    let summary = app
        .import_native_summary(&job.archive_path, &options)
        .await?;
    Ok((
        MigrationSummary::from_import(MigrationFormat::Fvoci, summary),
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
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let bytes = read_bounded_file(&job.archive_path, limits.max_trello_json_bytes).await?;
    let author_map = job.author_map.clone();
    let mut staged = tokio::task::spawn_blocking(move || {
        let mut staged = crate::app::import::trello::convert_trello_bytes(&bytes, &limits)?;
        apply_staged_authors(&mut staged, &author_map);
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
        return Ok((
            MigrationSummary::from_import(MigrationFormat::Trello, staged.summary),
            product,
        ));
    }
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        ..ImportOptions::default()
    };
    let summary = app
        .commit_staged_archive(staged, FileOrigin::Nowhere, &options, &limits)
        .await?;
    Ok((
        MigrationSummary::from_import(MigrationFormat::Trello, summary),
        product,
    ))
}

async fn commit_bundle(
    app: &App,
    job: &CommitJob,
    format: MigrationFormat,
    preopened_bundle: Option<SafeBundle>,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let bundle = match preopened_bundle {
        Some(opened) => opened,
        None => SafeBundle::open(&job.archive_path, &app.config().tmp_dir(), limits).await?,
    };
    let mut staged = convert_markdown_bundle(app, &bundle, &limits, format).await?;
    if format == MigrationFormat::Obsidian {
        rename_default_obsidian_wiki(&mut staged.containers, &job.upload.name);
    }
    apply_staged_authors(&mut staged, &job.author_map);
    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);

    let product = format.descriptor().source_product.to_owned();
    if staged.containers.is_empty() {
        return Ok((
            MigrationSummary::from_import(format, staged.summary),
            product,
        ));
    }
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        ..ImportOptions::default()
    };
    let summary = app
        .commit_staged_archive(staged, FileOrigin::Bundle(&bundle), &options, &limits)
        .await?;
    Ok((MigrationSummary::from_import(format, summary), product))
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
        if item.container.kind == ContainerKind::Wiki && item.container.title == "Obsidian vault" {
            fallback.clone_into(&mut item.container.title);
        }
    }
}

pub(super) fn filter_duplicate_staged(
    containers: &mut Vec<StagedContainer>,
    summary: &mut ImportSummary,
    existing: &HashSet<(ContainerKind, String)>,
) {
    if existing.is_empty() {
        return;
    }
    let mut left_out = HashMap::new();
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
            for block in &item.blocks {
                left_out.insert(block.id.clone(), block.title.clone());
            }
            false
        } else {
            true
        }
    });
    if !left_out.is_empty() {
        unlink_left_out(containers, &left_out, summary);
    }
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

/// The links of the Launchpad to the containers the import made. The import is stored
/// whatever this finds: a container that cannot be read back is logged and has no link
/// (the summary still counts it), and the caller is not told the import failed.
async fn load_created_containers(
    app: &App,
    workspace_id: &str,
    container_ids: &[String],
) -> Vec<CreatedMigrationContainer> {
    let mut created = Vec::with_capacity(container_ids.len());
    for cid in container_ids {
        let container = match app.store().get_container(cid).await {
            Ok(container) => container,
            Err(error) => {
                tracing::warn!(%error, container_id = %cid, "an imported container has no link");
                continue;
            }
        };
        let path = container_route_path(workspace_id, container.kind, &container.id);
        created.push(CreatedMigrationContainer {
            id: container.id,
            kind: container.kind,
            title: container.title,
            path,
        });
    }
    created
}
