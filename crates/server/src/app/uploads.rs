//! Unified TUS v1.0.0 resumable upload engine backed by [`super::blob_sink`] and
//! per-organization atomic storage reservations.
//!
//! Replaces the legacy bespoke chunked upload dialect across the server and web app,
//! and serves as the shared resumable upload engine for Wave 25A (oCIS/WebDAV TUS)
//! and Wave 25C.

mod commit;
mod dav_commit;
mod patch;
mod reap;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::Stream;
use fvoci_model::{BlobKey, CleanFilename, Sha256Digest, Upload, UploadPurpose, new_id};
use fvoci_store::ClaimedImportUpload;

use super::App;
use super::upload_limits::{remove_files_with_prefix, remove_local_file};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing, Reason};
use crate::metrics::UploadAbortReason;

pub(crate) use patch::TusPatchAt;
pub use patch::{CompletedTusFile, TusPatchOutcome};
pub use reap::CleanedUp;

/// TUS protocol version implemented by this server.
pub const TUS_RESUMABLE: &str = "1.0.0";

/// Supported TUS extensions advertised via `Tus-Extension`.
pub const TUS_EXTENSIONS: &str = "creation,creation-with-upload,checksum,expiration,termination";

/// Supported `Upload-Checksum` digest algorithm advertised via `Tus-Checksum-Algorithm`.
pub const TUS_CHECKSUM_ALGORITHM: &str = "sha256";

/// Maximum open TUS sessions per user at any time.
pub const MAX_OPEN_UPLOADS: i64 = 8;

/// Default lifetime constant used by file reconciliation (`reconcile.rs`) for unrecorded
/// object age checks (2 hours, matching default `upload_expiration_seconds`).
pub const UPLOAD_LIFETIME_MILLIS: i64 = 2 * 60 * 60 * 1000;

/// Grace window before cleaning up a closed upload row (10 minutes).
pub const CLOSED_UPLOAD_GRACE_MILLIS: i64 = 10 * 60 * 1000;

/// Idle read timeout per upload stream chunk before failing the request.
pub(crate) const PART_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Stale `PATCH` lease age after which a crashed `PATCH` is treated as abandoned (5 min).
pub(super) const STALE_PATCH_LEASE_MILLIS: i64 = 5 * 60 * 1000;

/// Heartbeat interval for refreshing `uploads.patching_since` while a slow `PATCH` streams
/// chunks, keeping healthy leases well below [`STALE_PATCH_LEASE_MILLIS`].
pub(super) const PATCH_LEASE_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Validated metadata for opening a TUS v1.0.0 upload session (`POST`).
#[derive(Debug, Clone)]
pub struct TusCreateRequest {
    /// Whether the upload targets a container file or a workspace archive import.
    pub purpose: UploadPurpose,
    /// Target container identifier for [`UploadPurpose::File`]; empty for imports.
    pub container_id: String,
    /// Target workspace identifier for [`UploadPurpose::Import`]; empty for files.
    pub workspace_id: String,
    /// Validated filename (`CleanFilename`).
    pub filename: CleanFilename,
    /// Declared total length in bytes (`Upload-Length`).
    pub size: u64,
    /// Optional MIME type from `Upload-Metadata`.
    pub content_type: String,
}

impl App {
    /// Applies a TUS v1.0.0 `PATCH` of `user_id` to `upload_id`, not a `dav` upload.
    ///
    /// # Errors
    ///
    /// Returns `404`, `409`, `413`, `429` (`Retry-After`), `460`, `507`, or `500`.
    pub async fn patch_tus_upload<S, E>(
        &self,
        upload_id: &str,
        user_id: &str,
        offset: i64,
        declared: Option<u64>,
        checksum: Option<Sha256Digest>,
        body: S,
    ) -> Result<TusPatchOutcome, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let at = TusPatchAt {
            upload_id,
            user_id,
            dav_root: None,
        };
        self.patch_tus_upload_at(at, offset, declared, checksum, body)
            .await
    }

    /// Opens a TUS v1.0.0 upload session, checking effective per-file / archive ceilings
    /// (`413`), pending-session limits (`429`) serialized under the upload-opening turn,
    /// and reserving logical storage quota up front (`507 storage_full`) in the same
    /// transaction that stores the session row.
    ///
    /// # Errors
    ///
    /// Returns `413` if `req.size` exceeds effective `max_file_bytes` / `max_import_bytes`,
    /// `507 storage_full` if the organization lacks quota room, `429` if open-session
    /// limits are exceeded, or store errors.
    pub async fn create_tus_upload(
        &self,
        user_id: &str,
        req: TusCreateRequest,
    ) -> Result<Upload, AppError> {
        self.create_tus_upload_with_mtime(user_id, req, None).await
    }

    /// Opens a TUS v1.0.0 session for WebDAV (`purpose == Dav`), preserving optional client
    /// `mtime` metadata from `Upload-Metadata`.
    ///
    /// # Errors
    ///
    /// Same as [`Self::create_tus_upload`].
    pub(crate) async fn create_dav_tus_upload(
        &self,
        user_id: &str,
        req: TusCreateRequest,
        client_mtime: Option<i64>,
    ) -> Result<Upload, AppError> {
        self.create_tus_upload_with_mtime(user_id, req, client_mtime)
            .await
    }

    async fn create_tus_upload_with_mtime(
        &self,
        user_id: &str,
        req: TusCreateRequest,
        client_mtime: Option<i64>,
    ) -> Result<Upload, AppError> {
        let storage_cap = match req.purpose {
            UploadPurpose::File | UploadPurpose::Dav => {
                let limits = self.file_limits().await?;
                if req.size > limits.largest_file {
                    return Err(limits.file_too_large());
                }
                Some(limits.max_storage_bytes)
            }
            UploadPurpose::Import => {
                let max_import = self.settings().largest_import().get();
                if req.size > max_import {
                    return Err(AppError::too_large(
                        format_args!("the archive is larger than {max_import} bytes"),
                        max_import,
                    )
                    .with_reason(Reason::ArchiveTooLarge));
                }
                None
            }
        };
        let (blob_id, path) = match req.purpose {
            UploadPurpose::File | UploadPurpose::Dav => {
                let id = new_id();
                let key = BlobKey::for_id(&id);
                (Some(id), key)
            }
            UploadPurpose::Import => (None, String::new()),
        };
        // Serialize open-upload count/pending-byte checks with row insertion.
        let _turn = self.opening_upload_turn().await;
        let now = now_millis();
        self.check_pending_upload_limits(user_id, req.size, now)
            .await?;

        let expires_at = now.saturating_add(self.config().uploads.expiration_millis());
        let upload = Upload {
            id: new_id(),
            user_id: user_id.to_owned(),
            purpose: req.purpose,
            container_id: req.container_id,
            workspace_id: req.workspace_id,
            name: req.filename.as_str().to_owned(),
            size: i64::try_from(req.size)
                .map_err(|_| AppError::internal("upload length exceeds i64"))?,
            offset: 0,
            content_type: req.content_type,
            created_at: now,
            expires_at,
            closed_at: None,
            multipart_id: String::new(),
            path,
            blob_id,
            reservation_id: None,
            sha256_state: None,
            part_etags: Vec::new(),
            staged_tail_bytes: 0,
            patching: false,
            patching_since: None,
            patch_lease: None,
            tail_lease: None,
            tail_sha256: None,
            completed_file_id: String::new(),
            client_mtime,
        };
        let created = self.store().create_tus_upload(&upload, storage_cap).await?;
        Ok(created)
    }

    /// Returns the user's live TUS upload session (`HEAD`), or a completed file upload
    /// within [`CLOSED_UPLOAD_GRACE_MILLIS`] so a lost final `PATCH` response can recover.
    ///
    /// # Errors
    ///
    /// Returns `404` if missing, expired, or owned by another user.
    pub async fn get_tus_upload(&self, upload_id: &str, user_id: &str) -> Result<Upload, AppError> {
        let now = now_millis();
        let closed_before = now.saturating_sub(CLOSED_UPLOAD_GRACE_MILLIS);
        self.store()
            .get_upload(upload_id, user_id, now, closed_before)
            .await
            .or_missing("upload")
    }

    /// Terminates an open TUS upload session (`DELETE`): atomically removes the row and
    /// releases its quota reservation, immediately aborts any S3 multipart upload, deletes
    /// any residual `< 10 MiB` staged tail / import file, and counts the abort metric.
    ///
    /// # Errors
    ///
    /// Returns `404` if no matching open session exists for `user_id`, or store errors.
    pub async fn terminate_tus_upload(
        &self,
        upload_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.abort_tus_upload(upload_id, user_id, UploadAbortReason::Terminated)
            .await
    }

    pub(crate) async fn abort_tus_upload(
        &self,
        upload_id: &str,
        user_id: &str,
        reason: UploadAbortReason,
    ) -> Result<(), AppError> {
        let Some(upload) = self
            .store()
            .terminate_tus_upload(upload_id, user_id)
            .await?
        else {
            return Err(AppError::not_found("upload"));
        };
        self.cleanup_upload_artifacts(&upload, reason).await;
        Ok(())
    }

    /// Claims a finished archive upload (`purpose == Import`, `offset == size`) for
    /// `POST /w/{workspaceId}/archive/import`, returning the upload and its staged file path.
    ///
    /// # Errors
    ///
    /// Returns `404` if missing/expired/wrong workspace, or `400` if wrong purpose or incomplete.
    pub(crate) async fn claim_import_upload(
        &self,
        upload_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<(Upload, PathBuf), AppError> {
        let claimed = self
            .store()
            .claim_import_upload(upload_id, user_id, workspace_id, now_millis())
            .await
            .or_missing("upload")?;
        match claimed {
            ClaimedImportUpload::Ready(upload) => {
                let path = self.tus_import_path(&upload.id);
                Ok((*upload, path))
            }
            ClaimedImportUpload::WrongPurpose => Err(AppError::bad_request(
                "the upload is for a file, not an archive import",
            )
            .with_field("uploadId")),
            ClaimedImportUpload::Incomplete { offset, size } => {
                Err(AppError::bad_request(format_args!(
                    "the archive upload is incomplete ({offset} of {size} bytes received)"
                ))
                .with_field("uploadId"))
            }
        }
    }

    /// Removes the upload row and staged archive file after `importArchive` completes or fails.
    pub(crate) async fn finish_import_upload(&self, upload: &Upload) {
        remove_local_file(&self.tus_import_path(&upload.id)).await;
        if let Err(error) = self.store().delete_upload(&upload.id).await {
            tracing::warn!(%error, upload_id = upload.id, "failed to delete completed import upload");
        }
    }

    /// Path to a lease-scoped TUS residual `< 10 MiB` staged tail file (under `tmp_dir`).
    pub(crate) fn tus_tail_path(&self, upload_id: &str, lease: &str) -> PathBuf {
        self.config()
            .tmp_dir()
            .join("tus-tails")
            .join(format!("{upload_id}.{lease}.tail"))
    }

    /// Path to a TUS local-backend streaming staging file (`> 10 MiB` on local disk).
    pub(crate) fn tus_local_path(&self, upload_id: &str) -> PathBuf {
        self.config()
            .tmp_dir()
            .join("tus-local")
            .join(format!("{upload_id}.blob"))
    }

    /// Path to a TUS archive import staging file (`purpose == Import`).
    pub(crate) fn tus_import_path(&self, upload_id: &str) -> PathBuf {
        self.config()
            .tmp_dir()
            .join("tus-imports")
            .join(format!("{upload_id}.archive"))
    }

    /// Path to a lease-scoped checksum-verification spool file for `> 10 MiB` `PATCH` slices.
    pub(crate) fn tus_verify_path(&self, upload_id: &str, lease: &str) -> PathBuf {
        self.config()
            .tmp_dir()
            .join("tus-verify")
            .join(format!("{upload_id}.{lease}.verify"))
    }

    async fn check_pending_upload_limits(
        &self,
        user_id: &str,
        added_bytes: u64,
        now: i64,
    ) -> Result<(), AppError> {
        let usage = self.store().upload_usage(user_id, now).await?;
        if usage.user_sessions >= MAX_OPEN_UPLOADS {
            return Err(AppError::limited(
                format_args!("you already have {MAX_OPEN_UPLOADS} uploads open"),
                Reason::TooManyUploads,
            )
            .with_limit(u64::try_from(MAX_OPEN_UPLOADS).unwrap_or(8)));
        }
        let user_cap = u64::try_from(self.limits().open_upload_bytes_of_a_user.max(0)).unwrap_or(0);
        let user_held = u64::try_from(usage.user_bytes.max(0)).unwrap_or(u64::MAX);
        if user_held.saturating_add(added_bytes) > user_cap {
            return Err(AppError::limited(
                "your open uploads exceed the pending byte limit",
                Reason::UploadsPending,
            )
            .with_limit(user_cap));
        }
        let server_cap = self.config().max_pending_upload_bytes;
        let server_held = u64::try_from(usage.server_bytes.max(0)).unwrap_or(u64::MAX);
        if server_held.saturating_add(added_bytes) > server_cap {
            return Err(AppError::limited(
                "the server's open uploads are at capacity",
                Reason::ServerUploadsPending,
            )
            .with_limit(server_cap));
        }
        Ok(())
    }

    /// Aborts any S3 multipart upload and removes all local scratch/tail files for `upload`.
    pub(super) async fn cleanup_upload_artifacts(
        &self,
        upload: &Upload,
        reason: UploadAbortReason,
    ) {
        if !upload.multipart_id.is_empty()
            && !upload.path.is_empty()
            && let Some(s3) = self.files().multipart()
            && let Err(error) = s3.abort_multipart(&upload.path, &upload.multipart_id).await
        {
            tracing::warn!(
                %error,
                upload_id = upload.id,
                multipart_id = upload.multipart_id,
                "failed to abort S3 multipart upload during cleanup"
            );
        }
        let prefix = format!("{}.", upload.id);
        remove_files_with_prefix(&self.config().tmp_dir().join("tus-tails"), &prefix).await;
        remove_files_with_prefix(&self.config().tmp_dir().join("tus-verify"), &prefix).await;
        remove_local_file(&self.tus_local_path(&upload.id)).await;
        remove_local_file(&self.tus_import_path(&upload.id)).await;
        self.metrics().upload_aborted(reason);
        tracing::info!(
            ?reason,
            upload_id = upload.id,
            "cleaned up aborted TUS upload"
        );
    }
    /// Refreshes `patching_since` for `lease`, or fails with `409 Conflict` if fenced.
    pub(super) async fn assert_tus_lease_held(
        &self,
        upload_id: &str,
        lease: &str,
    ) -> Result<(), AppError> {
        let held = self
            .store()
            .refresh_tus_patch_lease(upload_id, lease, now_millis())
            .await?;
        if !held {
            return Err(AppError::conflict(
                "TUS upload lease was taken over by another PATCH",
            ));
        }
        Ok(())
    }

    pub(super) async fn refresh_lease_if_due(
        &self,
        upload_id: &str,
        lease: &str,
        last_refresh: &mut Instant,
    ) -> Result<(), AppError> {
        if last_refresh.elapsed() < PATCH_LEASE_REFRESH_INTERVAL {
            return Ok(());
        }
        self.assert_tus_lease_held(upload_id, lease).await?;
        *last_refresh = Instant::now();
        Ok(())
    }
}

/// Ensures `uploads.patching` is released for this `patch_lease` alone if a `PATCH` aborts,
/// fails checksum, or disconnects.
pub(super) struct PatchLeaseGuard {
    app: App,
    upload_id: String,
    patch_lease: String,
    active: bool,
    /// The root of the tree a `dav` upload's request was let write ([`TusPatchAt`]).
    dav_root: Option<String>,
}

impl PatchLeaseGuard {
    pub(super) fn new(app: App, upload_id: String, patch_lease: String) -> Self {
        Self {
            app,
            upload_id,
            patch_lease,
            active: true,
            dav_root: None,
        }
    }

    pub(super) fn disarm(&mut self) {
        self.active = false;
    }

    pub(super) async fn release_now(&mut self) {
        if self.active {
            self.active = false;
            if let Err(error) = self
                .app
                .store()
                .release_tus_patch(&self.upload_id, &self.patch_lease)
                .await
            {
                tracing::warn!(%error, upload_id = self.upload_id, "failed to release TUS patch lease");
            }
        }
    }
}

impl Drop for PatchLeaseGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let app = self.app.clone();
        let upload_id = std::mem::take(&mut self.upload_id);
        let patch_lease = std::mem::take(&mut self.patch_lease);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Err(error) = app
                    .store()
                    .release_tus_patch(&upload_id, &patch_lease)
                    .await
                {
                    tracing::warn!(%error, upload_id, "failed to release TUS patch lease on drop");
                }
            });
        }
    }
}
