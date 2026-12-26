//! Attachment streaming (`GET`/`Range` and `O(1)`-memory `PUT`) with cancel-safe orphan
//! cleanup and post-stream exclusive write-lock re-checking for `/dav/vault/**`.

use std::ops::Range;

use fvoci_model::dav::DavNodeKind;
use fvoci_model::{CleanFilename, FileRecord};
use fvoci_store::DeleteFileOutcome;
use tokio::io::AsyncRead;

use super::tree::{ContainerTree, VaultAttachmentEntry};
use super::write::VaultPutOutcome;
use super::{VaultKey, VaultWorkspace, WriteLockScope, attachment_etag};
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;
use crate::storage::{FileStream, StorageError};

/// Post-stream write-lock re-check parameters for [`VaultWorkspace::put_attachment`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct AttachmentLockCheck<'a> {
    pub(crate) path: &'a str,
    pub(crate) scope: WriteLockScope,
    pub(crate) submitted_tokens: &'a [String],
}

/// Why a streaming attachment `PUT` failed.
#[derive(Debug)]
pub(crate) enum AttachmentPutError {
    /// An active exclusive write lock appeared before promotion/commit (`423 Locked`).
    Locked { path: String, kind: DavNodeKind },
    /// Application, storage, or database error.
    App(AppError),
}

/// Cancel-safe RAII drop guard that cleans up an upload row and blob nothing keeps via a
/// detached task if the `PUT` future is cancelled before the upload is pinned (a new
/// attachment) or has become a version of a pinned one (an overwrite).
struct OrphanUploadGuard {
    app: App,
    container_id: String,
    stored_name: String,
    armed: bool,
}

impl OrphanUploadGuard {
    fn new(app: App, container_id: String, stored_name: String) -> Self {
        Self {
            app,
            container_id,
            stored_name,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    /// Removes the upload before the failed `PUT` is answered. The guard stays armed until
    /// that is done, so a cancelled removal is taken up by [`Drop`].
    async fn remove_upload(&mut self) {
        cleanup_orphan_upload_with_app(&self.app, &self.container_id, &self.stored_name).await;
        self.disarm();
    }
}

impl Drop for OrphanUploadGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let app = self.app.clone();
        let container_id = std::mem::take(&mut self.container_id);
        let stored_name = std::mem::take(&mut self.stored_name);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                cleanup_orphan_upload_with_app(&app, &container_id, &stored_name).await;
            });
        }
    }
}

impl VaultWorkspace {
    /// Opens a byte stream (optional byte range) for a stored container attachment.
    ///
    /// # Errors
    ///
    /// Returns `404` when the blob is missing or its path names no stored object, and a
    /// server error on storage failure or when the stored object is not as long as its
    /// record says: the answer's `Content-Length` is the record's, and a sync client would
    /// take the cut or overlong body for the file.
    pub(crate) async fn open_attachment_stream(
        &self,
        record: &FileRecord,
        range: Option<Range<u64>>,
    ) -> Result<FileStream, AppError> {
        let opened = self
            .app
            .files()
            .open(&record.path, range)
            .await
            .map_err(|err| match err {
                StorageError::NotFound(_) | StorageError::InvalidPath(_) => {
                    AppError::not_found("file")
                }
                other => AppError::internal(format_args!("attachment read failed: {other}")),
            })?;
        if u64::try_from(record.size) != Ok(opened.size) {
            return Err(AppError::internal(format_args!(
                "the stored attachment at {} is {} bytes long, its record says {}",
                record.path, opened.size, record.size
            )));
        }
        Ok(opened.stream)
    }

    /// Streams an attachment upload into `tree`'s `attachments/` folder (`O(1)` memory).
    /// Re-checks active write locks after streaming and uses a cancel-safe RAII guard so
    /// aborted overwrites never leave orphan rows or blobs behind.
    ///
    /// # Errors
    ///
    /// Returns [`AttachmentPutError::Locked`] (`423`) or [`AttachmentPutError::App`].
    pub(crate) async fn put_attachment(
        &self,
        tree: &ContainerTree,
        filename: &str,
        existing: Option<&VaultAttachmentEntry>,
        reader: &mut (dyn AsyncRead + Send + Unpin),
        lock_check: AttachmentLockCheck<'_>,
    ) -> Result<VaultPutOutcome, AttachmentPutError> {
        self.require_write().map_err(AttachmentPutError::App)?;
        let on = self
            .app
            .reach(&self.user_id, &tree.container.id)
            .await
            .map_err(AttachmentPutError::App)?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to upload attachment",
        )
        .map_err(AttachmentPutError::App)?;
        let clean = CleanFilename::parse_exact_segment(filename)
            .map_err(|unfit| AppError::bad_request(format_args!("invalid filename: {unfit}")))
            .map_err(AttachmentPutError::App)?;
        if !clean.is_windows_safe() {
            return Err(AttachmentPutError::App(AppError::bad_request(
                "attachment filename is not portable across operating systems",
            )));
        }
        let upload_id = self
            .app
            .save_file_by(reader, &tree.container.id, &clean, &self.user_id)
            .await
            .map_err(AttachmentPutError::App)?;
        let mut guard = OrphanUploadGuard::new(
            self.app.clone(),
            tree.container.id.clone(),
            upload_id.clone(),
        );
        if let Err((path, kind)) = self.runtime().check_write_locks(
            VaultKey::new(&self.org_id, &self.workspace_id, lock_check.path),
            &self.user_id,
            lock_check.scope,
            lock_check.submitted_tokens,
        ) {
            guard.remove_upload().await;
            return Err(AttachmentPutError::Locked { path, kind });
        }
        if let Some(att) = existing {
            return self
                .promote_attachment_version(tree, att, &upload_id, &mut guard)
                .await;
        }
        if let Err(err) = self
            .app
            .store()
            .pin_vault_attachment(&tree.container.id, &upload_id)
            .await
        {
            guard.remove_upload().await;
            return Err(AttachmentPutError::App(err.into()));
        }
        guard.disarm();
        let record = self
            .app
            .file_record(&tree.container.id, &upload_id)
            .await
            .map_err(AttachmentPutError::App)?
            .ok_or_else(|| {
                AttachmentPutError::App(AppError::internal("uploaded file record missing"))
            })?;
        Ok(VaultPutOutcome {
            created: true,
            etag: attachment_etag(&record),
            block_id: record.id,
        })
    }

    /// Makes the upload the next version of the attachment `att`.
    ///
    /// The attachment is pinned before its bytes are replaced: were the pin to fail after
    /// the new version is written, the client would be told the `PUT` failed while its
    /// bytes are live and free to be garbage-collected.
    async fn promote_attachment_version(
        &self,
        tree: &ContainerTree,
        att: &VaultAttachmentEntry,
        upload_id: &str,
        guard: &mut OrphanUploadGuard,
    ) -> Result<VaultPutOutcome, AttachmentPutError> {
        if let Err(err) = self
            .app
            .store()
            .pin_vault_attachment(&tree.container.id, &att.record.stored_name)
            .await
        {
            guard.remove_upload().await;
            return Err(AttachmentPutError::App(err.into()));
        }
        let promoted = self
            .app
            .add_file_version(
                &tree.container.id,
                &att.record.stored_name,
                att.record.version,
                upload_id,
                &self.user_id,
            )
            .await;
        if let Err(err) = promoted {
            guard.remove_upload().await;
            return Err(AttachmentPutError::App(err));
        }
        guard.disarm();
        let updated = self
            .app
            .file_record(&tree.container.id, &att.record.stored_name)
            .await
            .map_err(AttachmentPutError::App)?
            .ok_or_else(|| AttachmentPutError::App(AppError::not_found("file")))?;
        Ok(VaultPutOutcome {
            created: false,
            etag: attachment_etag(&updated),
            block_id: updated.id,
        })
    }
}

async fn cleanup_orphan_upload_with_app(app: &App, container_id: &str, stored_name: &str) {
    match app
        .store()
        .delete_unreferenced_file(container_id, stored_name, None)
        .await
    {
        Ok(DeleteFileOutcome::Deleted {
            file,
            zeroed_blob_paths,
        }) => {
            app.remove_files(&[*file]).await;
            app.remove_zeroed_blobs(&zeroed_blob_paths).await;
        }
        Ok(
            DeleteFileOutcome::NotFound
            | DeleteFileOutcome::Referenced
            | DeleteFileOutcome::VersionMismatch,
        ) => {}
        Err(err) => {
            tracing::warn!(
                container_id,
                stored_name,
                error = %err,
                "failed to clean up orphan attachment upload after version promotion error"
            );
        }
    }
}
