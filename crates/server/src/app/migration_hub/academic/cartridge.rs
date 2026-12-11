//! A Common Cartridge (`.imscc`) through the hub: its dry run counts the units and
//! files of the course it would make, and its commit makes the course, private to the
//! importer, its files streamed into blobs, in one transaction.

use std::collections::HashSet;
use std::path::Path;

use fvoci_model::{BlockType, ContainerKind};

use super::super::commit::{CommitJob, filter_duplicate_staged};
use super::super::inspect::RawInspection;
use super::super::registry::{MigrationFormat, MigrationTargetModule};
use super::super::wire::MigrationSummary;
use super::scan_limits;
use crate::app::App;
use crate::app::import::ImportOptions;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::cartridge::convert_cartridge;
use crate::app::import::staged::FileOrigin;
use crate::app::import::summary::{BundleLimits, MAX_REPORTED_WARNINGS};
use crate::error::AppError;

/// The product a cartridge comes from: Canvas writes its own `course_settings/`.
fn product_of(bundle: &SafeBundle) -> &'static str {
    if bundle
        .entries()
        .iter()
        .any(|entry| entry.path.starts_with("course_settings/"))
    {
        "Canvas LMS (Common Cartridge)"
    } else {
        "Moodle / Common Cartridge"
    }
}

async fn open_cartridge(
    app: &App,
    path: &Path,
    limits: &BundleLimits,
) -> Result<SafeBundle, AppError> {
    SafeBundle::open(path, &app.config().tmp_dir(), scan_limits(limits)).await
}

/// The dry run of a cartridge: the course converted in memory, nothing stored.
pub(in super::super) async fn inspect_cartridge(
    app: &App,
    path: &Path,
    limits: &BundleLimits,
) -> Result<RawInspection, AppError> {
    let bundle = open_cartridge(app, path, limits).await?;
    let staged = convert_cartridge(&bundle, limits, "course.imscc").await?;
    let units = staged
        .containers
        .iter()
        .flat_map(|course| &course.blocks)
        .filter(|block| block.block_type == BlockType::Unit)
        .count();
    let files = staged.containers.iter().map(|c| c.files.len()).sum();
    let warnings = staged
        .summary
        .skipped
        .iter()
        .chain(&staged.summary.warnings)
        .take(MAX_REPORTED_WARNINGS)
        .cloned()
        .collect();
    Ok(RawInspection {
        format: MigrationFormat::CommonCartridge,
        source_product: product_of(&bundle).to_owned(),
        target_modules: vec![MigrationTargetModule::Course],
        estimated_items: units,
        attachment_count: files,
        raw_authors: Vec::new(),
        warnings,
    })
}

/// Makes the cartridge's course, private to the importer, in one transaction with its
/// chapters, units and files; a course of the same title the workspace has already is
/// skipped when the importer asked to skip duplicates.
pub(in super::super) async fn commit_cartridge(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let bundle = open_cartridge(app, &job.archive_path, &limits).await?;
    let product = product_of(&bundle).to_owned();
    let mut staged = convert_cartridge(&bundle, &limits, &job.upload.name).await?;
    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);
    if staged.containers.is_empty() {
        return Ok((
            MigrationSummary::from_import(MigrationFormat::CommonCartridge, staged.summary),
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
    Ok((
        MigrationSummary::from_import(MigrationFormat::CommonCartridge, summary),
        product,
    ))
}
