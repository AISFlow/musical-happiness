//! Where an import starts: the upload it reads, and the converter its format names.

use std::path::Path;

use fvoci_model::Upload;

use super::notes::NoteImport;
use super::staged::FileOrigin;
use super::summary::{BundleLimits, ImportFormat, ImportSummary};
use super::{ImportOptions, bundle, obsidian, trello};
use crate::app::App;
use crate::error::AppError;

impl App {
    /// Imports a completed TUS archive upload (`purpose == Import`) and always cleans up
    /// the upload session and staged archive file afterward.
    ///
    /// # Errors
    ///
    /// Returns validation, storage, or database errors from archive import.
    pub async fn import_upload_with_format(
        &self,
        upload: &Upload,
        path: &Path,
        format: ImportFormat,
    ) -> Result<ImportSummary, AppError> {
        self.import_upload_grouped(upload, path, format, NoteImport::default())
            .await
    }

    /// Imports a completed TUS archive upload as [`App::import_upload_with_format`] does,
    /// an export of notes as `notes` asks, its wiki named by the upload's file where the
    /// export names none (the file name of `notes` is the upload's).
    ///
    /// # Errors
    ///
    /// Returns validation, storage, or database errors from archive import.
    pub async fn import_upload_grouped(
        &self,
        upload: &Upload,
        path: &Path,
        format: ImportFormat,
        notes: NoteImport,
    ) -> Result<ImportSummary, AppError> {
        if let Err(error) = format.validate_upload(&upload.name, upload.size) {
            self.finish_import_upload(upload).await;
            return Err(error);
        }
        let result = if format.is_notes() {
            let notes = NoteImport {
                file_name: Some(upload.name.clone()),
                ..notes
            };
            self.import_notes(path, format, &upload.workspace_id, &upload.user_id, &notes)
                .await
        } else {
            self.import_external_archive(path, format, &upload.workspace_id, &upload.user_id)
                .await
        };
        self.finish_import_upload(upload).await;
        result
    }

    /// Imports an archive or external export file at `path` into `workspace_id` on
    /// behalf of `modified_by`, returning a structured summary of created items, skipped
    /// items, and non-fatal warnings.
    ///
    /// # Errors
    ///
    /// Returns 404 if `workspace_id` does not exist in this organization or `modified_by`
    /// is not a non-guest member; 400 or 413 if the input fails security, format, size,
    /// depth, or allowlist validation; and 500 on storage or database failure. Any error
    /// leaves zero containers, blocks, and files stored.
    pub async fn import_external_archive(
        &self,
        path: &Path,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
    ) -> Result<ImportSummary, AppError> {
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits::for_largest_file(largest_file);
        self.import_external_archive_with_limits(path, format, workspace_id, modified_by, limits)
            .await
    }

    /// Like [`App::import_external_archive`], with caller-supplied [`BundleLimits`] applied
    /// to external formats. Native `fvoci` archives use the server's fixed native archive
    /// bounds and organization file limit.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`App::import_external_archive`].
    pub async fn import_external_archive_with_limits(
        &self,
        path: &Path,
        format: ImportFormat,
        workspace_id: &str,
        modified_by: &str,
        limits: BundleLimits,
    ) -> Result<ImportSummary, AppError> {
        let (options, limits) = self
            .import_bounds(workspace_id, modified_by, limits)
            .await?;
        match format {
            ImportFormat::Fvoci => self.import_native_summary(path, &options).await,
            ImportFormat::Trello => {
                let staged = trello::convert_trello_file(path, &limits).await?;
                self.commit_staged_archive(staged, FileOrigin::Nowhere, &options, &limits)
                    .await
            }
            ImportFormat::Notion | ImportFormat::Obsidian => {
                let temp_root = self.config().tmp_dir();
                let bundle = bundle::SafeBundle::open(path, &temp_root, limits).await?;
                let staged =
                    obsidian::convert_bundle(format, &bundle, &limits, options.page_limits).await?;
                self.commit_staged_archive(staged, FileOrigin::Bundle(&bundle), &options, &limits)
                    .await
            }
            ImportFormat::Evernote
            | ImportFormat::Keep
            | ImportFormat::Bear
            | ImportFormat::AppleNotes
            | ImportFormat::Logseq
            | ImportFormat::Roam => {
                let notes = NoteImport::default();
                self.import_notes_within(path, format, &notes, &options, &limits)
                    .await
            }
        }
    }

    /// Checks that `modified_by` may import into `workspace_id`, and gives the options of
    /// the import with `limits` held to the organization's largest file.
    pub(super) async fn import_bounds(
        &self,
        workspace_id: &str,
        modified_by: &str,
        limits: BundleLimits,
    ) -> Result<(ImportOptions, BundleLimits), AppError> {
        self.require_import_workspace(workspace_id, modified_by)
            .await?;
        let largest_file = self.file_limits().await?.largest_file;
        let limits = BundleLimits {
            max_file_bytes: limits.max_file_bytes.min(largest_file),
            ..limits
        };
        let options = ImportOptions {
            workspace_id: workspace_id.to_owned(),
            modified_by: modified_by.to_owned(),
            page_limits: self.limits().pages,
            ..ImportOptions::default()
        };
        Ok((options, limits))
    }
}
