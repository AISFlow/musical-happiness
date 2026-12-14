//! Soft-Landing Migration Wizard Hub service layer (`Wave 29W`).
//!
//! Wraps existing workspace importers (`.fvoci`, Notion `.zip`, Obsidian/Markdown `.zip`,
//! Trello `JSON`, `.hwp`/`.hwpx`/`.docx`, `.xlsx`/`.csv`) behind an extensible format
//! registry ([`MIGRATION_REGISTRY`]), read-only dry-run format sniffing & author discovery,
//! and atomic author-mapped commit.

mod academic;
#[cfg(test)]
pub(crate) use academic::stage_media_for_test;
mod authors;
mod commit;
mod commit_files;
mod exports;
mod inspect;
mod inspect_native;
mod left_out;
mod registry;
mod sniff;
#[cfg(test)]
mod tests;
mod wire;

use std::path::{Path, PathBuf};

use fvoci_model::{CleanFilename, OrgRole, UploadPurpose, WorkspaceRole};

use crate::app::doomed::Doomed;
use crate::app::{App, Slot};
use crate::auth::secret::new_secret;
use crate::error::{AppError, Reason};

pub use registry::{
    ConceptBridgeKey, MAX_INSPECT_MULTIPART_BYTES, MIGRATION_REGISTRY, MigrationFormat,
    MigrationFormatDescriptor, MigrationTargetModule, ParseMigrationFormatError,
    container_route_path,
};
pub use wire::{
    CommitMigrationRequest, CommitMigrationResponse, CreatedMigrationContainer,
    DetectedMigrationAuthor, InspectMigrationRequest, InspectMigrationResponse, MigrationSummary,
    MigrationWorkspaceMember,
};

/// Self-deleting temporary scratch directory holding a streamed multipart inspect payload.
pub(crate) struct InspectScratch {
    _guard: Doomed,
    path: PathBuf,
}

impl InspectScratch {
    /// Path to the streamed payload file inside the scratch directory.
    #[must_use]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl App {
    /// Creates an isolated self-deleting scratch file under `tmp_dir` for streaming a
    /// multipart `/migrations/inspect` upload directly to disk without buffering 64 MiB in RAM.
    ///
    /// # Errors
    ///
    /// Returns 500 if the scratch directory or file cannot be created.
    pub(crate) async fn open_inspect_scratch(
        &self,
    ) -> Result<(InspectScratch, tokio::fs::File), AppError> {
        let temp_dir = self
            .config()
            .tmp_dir()
            .join(format!("migration-inspect-{}", new_secret()));
        tokio::fs::create_dir_all(&temp_dir).await.map_err(|e| {
            AppError::internal(format_args!("cannot create inspect scratch dir: {e}"))
        })?;
        let guard = Doomed::directory(temp_dir.clone());
        let path = temp_dir.join("payload.bin");
        let file = tokio::fs::File::create(&path).await.map_err(|e| {
            AppError::internal(format_args!("cannot create inspect scratch file: {e}"))
        })?;
        Ok((
            InspectScratch {
                _guard: guard,
                path,
            },
            file,
        ))
    }

    /// Inspects an already-uploaded TUS `purpose == Import` archive session read-only
    /// (zero database mutations, upload remains open for subsequent commit).
    ///
    /// Acquires a bounded per-user/server import slot for the duration of inspection:
    /// the inspection runs as tracked work that holds the slot until it ends, also when
    /// the request that asked for it is gone.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace or upload does not belong to `user_id`, 400 if the
    /// upload is incomplete, for a file rather than an import, or fails format validation,
    /// 413 if archive bounds are exceeded, 422 on encrypted/unreadable documents, or 429
    /// when concurrent import slots are saturated.
    pub async fn inspect_migration_upload(
        &self,
        upload_id: &str,
        format: Option<MigrationFormat>,
        (user_id, workspace_id): (&str, &str),
        org_role: Option<OrgRole>,
    ) -> Result<InspectMigrationResponse, AppError> {
        self.require_import_workspace(workspace_id, user_id).await?;
        let upload = self.workspace_upload(upload_id, user_id).await?;
        if upload.closed_at.is_some() {
            return Err(AppError::not_found("upload"));
        }
        if upload.purpose != UploadPurpose::Import {
            return Err(
                AppError::bad_request("the upload is for a file, not a migration import")
                    .with_field("uploadId"),
            );
        }
        if upload.patching || upload.offset < upload.size {
            return Err(AppError::bad_request(format_args!(
                "the archive upload is incomplete ({} of {} bytes received)",
                upload.offset, upload.size
            ))
            .with_field("uploadId"));
        }
        if upload.size <= 0 {
            return Err(AppError::bad_request("cannot inspect an empty upload"));
        }
        let slot = self.start_import(user_id)?;
        let archive_path = self.tus_import_path(&upload.id);
        let (app, user_id, workspace_id) =
            (self.clone(), user_id.to_owned(), workspace_id.to_owned());
        self.spawn_tracked(async move {
            let caller = (user_id.as_str(), workspace_id.as_str());
            let inspection = inspect::sniff_and_inspect(
                &app,
                &archive_path,
                &upload.name,
                format,
                caller,
                org_role,
            );
            inspection_work(slot, inspection).await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("migration inspection failed: {error}")))?
    }

    /// Inspects a streamed multipart scratch file (`<= 64 MiB`) read-only while holding
    /// the caller's pre-acquired import [`Slot`] (zero database mutations). The
    /// inspection runs as tracked work that owns the slot and the scratch file until it
    /// ends, also when the request that asked for it is gone.
    ///
    /// # Errors
    ///
    /// Returns 404 if `user_id` is not a non-guest member of `workspace_id`, 400/413/422
    /// on filename, byte limit, or format validation failures, or 500 on I/O failure.
    #[expect(
        clippy::too_many_arguments,
        reason = "internal handler entry threads streamed scratch file, bounds, and held slot"
    )]
    pub(crate) async fn inspect_migration_scratch(
        &self,
        scratch: InspectScratch,
        file_name: &str,
        byte_len: u64,
        user_id: &str,
        workspace_id: &str,
        org_role: Option<OrgRole>,
        slot: Slot,
    ) -> Result<InspectMigrationResponse, AppError> {
        self.require_import_workspace(workspace_id, user_id).await?;
        let clean_name = CleanFilename::parse(file_name).map_err(|unfit| {
            AppError::bad_request(format_args!("the uploaded filename {unfit}"))
        })?;
        if byte_len == 0 {
            return Err(AppError::bad_request("cannot inspect an empty file"));
        }
        if byte_len > MAX_INSPECT_MULTIPART_BYTES {
            return Err(AppError::payload_too_large(MAX_INSPECT_MULTIPART_BYTES)
                .with_reason(Reason::FileTooLarge));
        }

        let (app, user_id, workspace_id) =
            (self.clone(), user_id.to_owned(), workspace_id.to_owned());
        self.spawn_tracked(async move {
            let caller = (user_id.as_str(), workspace_id.as_str());
            let name = clean_name.as_str();
            let inspection =
                inspect::sniff_and_inspect(&app, scratch.path(), name, None, caller, org_role);
            inspection_work(slot, inspection).await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("migration inspection failed: {error}")))?
    }

    /// Validates permissions and `authorMap`, claims a completed TUS `purpose == Import`
    /// upload, commits the migration atomically, and cleans up the TUS upload afterward.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace or upload is unreachable, 400 on invalid `authorMap`
    /// or archive validation errors, 413/422 on payload/document failures, or 429 when
    /// concurrent import limits are saturated.
    pub async fn commit_migration_upload(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
        req: CommitMigrationRequest,
        accept_language: Option<&str>,
    ) -> Result<CommitMigrationResponse, AppError> {
        self.require_import_workspace(workspace_id, user_id).await?;
        let preview = self.workspace_upload(&req.upload_id, user_id).await?;
        if preview.closed_at.is_some() {
            return Err(AppError::not_found("upload"));
        }
        if preview.purpose != UploadPurpose::Import {
            return Err(
                AppError::bad_request("the upload is for a file, not a migration import")
                    .with_field("uploadId"),
            );
        }
        let author_map = authors::validate_author_map(self, workspace_id, &req.author_map).await?;
        let slot = self.start_import(user_id)?;
        let (upload, archive_path) = self
            .claim_import_upload(&req.upload_id, user_id, workspace_id)
            .await?;

        let app = self.clone();
        let job = commit::CommitJob {
            upload,
            archive_path,
            requested_format: req.format,
            author_map,
            skip_duplicates: req.skip_duplicates,
            keep_scheduling: req.keep_scheduling,
            workspace_id: workspace_id.to_owned(),
            user_id: user_id.to_owned(),
            role,
            accept_language: accept_language.map(str::to_owned),
            slot: Some(slot.share()),
        };
        self.spawn_tracked(slot.hold(async move { commit::execute_commit_job(&app, job).await }))
            .await
            .map_err(|error| AppError::internal(format_args!("migration commit failed: {error}")))?
            .map_err(AppError::outside_the_request)
    }
}

/// An inspection as the tracked work it runs as, the upload's and the multipart file's
/// alike: holding `slot` while it runs, and while what it leaves running off the runtime
/// past its deadline runs ([`Slot::hold`]), so that a late inspection does not give the
/// user's place back while its parser still reads.
fn inspection_work<F: Future>(slot: Slot, inspection: F) -> impl Future<Output = F::Output> {
    slot.hold(inspection)
}
