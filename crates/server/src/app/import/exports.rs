//! The exports of other apps staged as the import route stages them, for the migration
//! hub: what a commit would store, where its files are read from, and the limits that
//! commit is held to. The hub summarizes the staged archive for its dry run and stores it
//! for its commit, with the converters and bounds of the import route.

use std::path::{Path, PathBuf};

use super::bundle::SafeBundle;
use super::notes::NoteImport;
use super::staged::{FileOrigin, StagedArchive};
use super::summary::{BundleLimits, ImportFormat, ImportSummary};
use super::{ImportOptions, confluence, personal, trackers};
use crate::app::App;
use crate::error::AppError;

/// An export staged, nothing of it stored.
pub(crate) struct StagedExport {
    /// What its commit would store.
    pub(crate) staged: StagedArchive,
    /// The limits its commit is held to.
    limits: BundleLimits,
    /// Where its files are read from.
    files: ExportFiles,
}

/// Where the files of a staged export are read from as it is committed.
pub(crate) enum ExportFiles {
    /// It has none.
    Nowhere,
    /// The bundle the export was read from.
    Bundle(Box<SafeBundle>),
    /// The uploaded file itself (an Evernote `.enex`).
    Upload(PathBuf),
}

impl StagedExport {
    /// The export `staged`, committed under `limits` with its files from `files`.
    pub(crate) fn new(staged: StagedArchive, limits: BundleLimits, files: ExportFiles) -> Self {
        Self {
            staged,
            limits,
            files,
        }
    }
}

impl App {
    /// Stages the export at `path`, uploaded as `file_name`, as the import route reads
    /// `format`, under `limits`.
    ///
    /// # Errors
    ///
    /// Those of the import route's converter of `format`, before anything is stored;
    /// 403 for Day One, which goes into a diary of the importer's own space only; and 400
    /// for a format that is not another app's export.
    pub(crate) async fn stage_export(
        &self,
        path: &Path,
        file_name: &str,
        format: ImportFormat,
        options: &ImportOptions,
        limits: BundleLimits,
    ) -> Result<StagedExport, AppError> {
        match format {
            ImportFormat::Ics
            | ImportFormat::Todoist
            | ImportFormat::Ticktick
            | ImportFormat::MsTodo => {
                personal::stage_personal_board(path, file_name, format, &limits).await
            }
            ImportFormat::Confluence => {
                let bundle = SafeBundle::open(path, &self.config().tmp_dir(), limits).await?;
                let staged =
                    confluence::convert_confluence_bundle(&bundle, &limits, options.page_limits)
                        .await?;
                Ok(StagedExport::new(
                    staged,
                    limits,
                    ExportFiles::Bundle(Box::new(bundle)),
                ))
            }
            ImportFormat::Jira
            | ImportFormat::Linear
            | ImportFormat::Github
            | ImportFormat::Asana => trackers::stage_tracker(path, format, &limits).await,
            ImportFormat::Evernote
            | ImportFormat::Keep
            | ImportFormat::Bear
            | ImportFormat::AppleNotes
            | ImportFormat::Logseq
            | ImportFormat::Roam => {
                let notes = NoteImport {
                    file_name: Some(file_name.to_owned()),
                    ..NoteImport::default()
                };
                self.stage_notes(path, format, &notes, options, &limits)
                    .await
            }
            ImportFormat::Dayone => Err(AppError::forbidden(
                "Day One imports are permitted only in a personal-space diary (`importDiaryDayOne`)",
            )),
            ImportFormat::Fvoci
            | ImportFormat::Trello
            | ImportFormat::Notion
            | ImportFormat::Obsidian => Err(AppError::bad_request(format_args!(
                "import format `{format}` is not another app's export"
            ))),
        }
    }

    /// Stores the staged `export` as the import route stores it.
    ///
    /// # Errors
    ///
    /// Those of a staged commit: nothing is stored on any of them.
    pub(crate) async fn commit_staged_export(
        &self,
        export: StagedExport,
        options: &ImportOptions,
    ) -> Result<ImportSummary, AppError> {
        let StagedExport {
            staged,
            limits,
            files,
        } = export;
        let origin = match &files {
            ExportFiles::Nowhere => FileOrigin::Nowhere,
            ExportFiles::Bundle(bundle) => FileOrigin::Bundle(bundle),
            ExportFiles::Upload(path) => FileOrigin::Upload(path),
        };
        self.commit_staged_archive(staged, origin, options, &limits)
            .await
    }
}
