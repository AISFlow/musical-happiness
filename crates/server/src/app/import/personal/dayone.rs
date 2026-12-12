//! Day One (`.zip` JSON + `photos/`) -> personal-space `Diary` (`ContainerKind::Diary`)
//! importer with streaming blob accounting, local `YYYY-MM-DD` timezone fidelity, and
//! non-destructive `HH:MM` divider merging.

use std::path::Path;
use std::time::Instant;

use fvoci_model::{ENTRIES_PER_DIARY, FileRecord};
use fvoci_store::personal_imports::{DiaryDayImport, DiaryImport, DiaryImportOutcome};

use super::dayone_days::{BuiltDays, build_day_imports};
use super::dayone_journal::read_dayone_json_entries;
use super::dayone_photos::PhotoCatalog;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::staged::FileOrigin;
use crate::app::import::staged_blobs::StagedBlobs;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary};
use crate::app::{App, Changes};
use crate::auth::now_millis;
use crate::error::AppError;

/// Imports a Day One `.zip` export at `path` into `diary_id` inside personal `workspace_id`.
pub(super) async fn import_dayone_zip(
    app: &App,
    path: &Path,
    org_id: &str,
    workspace_id: &str,
    diary_id: &str,
    user_id: &str,
    limits: BundleLimits,
) -> Result<ImportSummary, AppError> {
    let flat_limits = BundleLimits {
        max_nested_zip_depth: 0,
        max_nested_zips: 0,
        ..limits
    };
    let deadline = Instant::now() + flat_limits.parse_timeout;
    let temp_root = app.config().tmp_dir();
    let bundle = SafeBundle::open(path, &temp_root, flat_limits).await?;

    let mut summary = ImportSummary::new(ImportFormat::Dayone);
    let raw_entries = read_dayone_json_entries(&bundle, &flat_limits, deadline).await?;
    if raw_entries.is_empty() {
        summary.container_ids = vec![diary_id.to_owned()];
        return Ok(summary);
    }

    let catalog = PhotoCatalog::from_bundle(
        &bundle,
        org_id,
        diary_id,
        user_id,
        flat_limits.max_file_bytes,
    );
    let now = now_millis();
    let BuiltDays {
        days: day_imports,
        entries: imported_entries,
        files: mut prepared_files,
        mut summary,
    } = tokio::task::spawn_blocking(move || {
        build_day_imports(
            raw_entries,
            catalog,
            &flat_limits,
            now,
            summary,
            BodyBudget::default(),
        )
    })
    .await
    .map_err(|error| {
        AppError::internal(format_args!("Day One conversion task failed: {error}"))
    })??;
    if day_imports.is_empty() {
        summary.container_ids = vec![diary_id.to_owned()];
        return Ok(summary);
    }

    let staged_blobs = StagedBlobs::stream_files(
        app,
        FileOrigin::Bundle(&bundle),
        &mut prepared_files,
        flat_limits.max_file_bytes,
    )
    .await?;

    let records: Vec<FileRecord> = prepared_files.into_iter().map(|f| f.record).collect();
    let day_keys: Vec<String> = day_imports.iter().map(|d| d.date.to_string()).collect();
    let commit_res =
        commit_diary_days(app, diary_id, &day_keys, day_imports, &records, user_id).await;
    let outcome = match commit_res {
        Ok(outcome) => {
            staged_blobs.settle();
            outcome
        }
        Err(error) => {
            staged_blobs
                .give_up_with(crate::app::loose_objects::Written::of_app_error(&error))
                .await;
            return Err(error);
        }
    };

    if !outcome.entries.is_empty() {
        app.tell(Changes::in_workspace(workspace_id).changed(outcome.entries));
    }
    summary.imported.entries = imported_entries;
    summary.imported.files = records.len();
    summary.container_ids = vec![diary_id.to_owned()];
    Ok(summary)
}

/// How many times the days are read again when an entry is made on one of them while the
/// import writes: past it, the import is refused (409) and may be asked for again.
const MAX_DIARY_IMPORT_RETRIES: usize = 3;

/// Writes the days, replacing the rooms of the entries they merge into. Which those are
/// is read before the write and checked in its transaction: an entry made on one of the
/// days in between, whose room would be left open with what its editor last had, makes
/// the store write nothing, and the days are read again.
async fn commit_diary_days(
    app: &App,
    diary_id: &str,
    day_keys: &[String],
    mut day_imports: Vec<DiaryDayImport>,
    records: &[FileRecord],
    user_id: &str,
) -> Result<DiaryImportOutcome, AppError> {
    for _ in 0..MAX_DIARY_IMPORT_RETRIES {
        let existing_rooms = app
            .store()
            .diary_entry_rooms_for_days(diary_id, day_keys)
            .await?;
        let known: Vec<String> = existing_rooms
            .iter()
            .map(|(entry, _)| entry.clone())
            .collect();
        let imported = if existing_rooms.is_empty() {
            let _structure = app.collab().changing_structure(app, diary_id).await;
            app.store()
                .import_diary_entries(
                    diary_id,
                    day_imports,
                    records,
                    ENTRIES_PER_DIARY,
                    user_id,
                    &known,
                )
                .await?
        } else {
            let diary_id = diary_id.to_owned();
            let records = records.to_vec();
            let user_id = user_id.to_owned();
            app.collab()
                .write_whole(app, existing_rooms, async move |inner| {
                    Ok(inner
                        .store()
                        .import_diary_entries(
                            &diary_id,
                            day_imports,
                            &records,
                            ENTRIES_PER_DIARY,
                            &user_id,
                            &known,
                        )
                        .await?)
                })
                .await?
        };
        match imported {
            DiaryImport::Stored(outcome) => return Ok(outcome),
            DiaryImport::Changed(days) => day_imports = days,
        }
    }
    Err(AppError::conflict(
        "the diary changed while the import wrote; please retry the import",
    ))
}
