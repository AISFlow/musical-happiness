//! Finalization, deduplication settlement, and abort cleanup for [`StreamingBlobSink`].

use bytes::Bytes;
use fvoci_model::{BlobRef, Sha256Digest};
use fvoci_store::{BlobCommitOutcome, CommitBlobFile};
use sha2::Digest as _;
use tokio::fs::File;
use tokio::io::AsyncWriteExt as _;

use super::{SinkOutcome, StreamingBlobSink};
use crate::app::App;
use crate::app::loose_objects::{WRITING_GRACE_MILLIS, Written};
use crate::app::upload_limits::remove_local_file;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::metrics::UploadAbortReason;

impl StreamingBlobSink {
    pub(super) async fn finish_inner(
        &mut self,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<SinkOutcome, AppError> {
        let res_id = self
            .reservation_id
            .clone()
            .ok_or_else(|| AppError::internal("blob sink already finalized"))?;
        let digest = Sha256Digest::from(<[u8; 32]>::from(self.hasher.clone().finalize()));
        let size = i64::try_from(self.total_written)
            .map_err(|_| AppError::internal("upload size overflow"))?;
        let blob = if self.multipart_id.is_none() && self.local_temp.is_none() {
            self.finish_short(digest, size, &res_id, attach).await?
        } else if let Some(mp_id) = self.multipart_id.clone() {
            self.finish_s3_multipart(mp_id, digest, size, &res_id, attach)
                .await?
        } else {
            self.finish_local_long(digest, size, &res_id, attach)
                .await?
        };
        Ok(SinkOutcome { blob })
    }

    async fn finish_short(
        &mut self,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<BlobRef, AppError> {
        let cap = self.limits.max_storage_bytes;
        if size == 0 {
            let blob = self
                .app
                .store()
                .commit_empty_blob(res_id, cap, attach)
                .await?;
            self.reservation_id = None;
            self.buffer.clear();
            return Ok(blob);
        }
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, size, res_id, cap, attach)
            .await?
        {
            self.reservation_id = None;
            self.buffer.clear();
            return Ok(existing);
        }
        let doom_at = now_millis().saturating_add(WRITING_GRACE_MILLIS);
        self.app
            .store()
            .mark_writing(&self.blob_path, doom_at)
            .await?;
        let bytes = Bytes::from(std::mem::take(&mut self.buffer));
        if let Err(error) = self.app.files().put_bytes(&self.blob_path, bytes).await {
            self.app
                .give_up_writing(&self.blob_path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(&self.blob_id, digest, size, res_id, cap, attach)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::Settled)
                    .await;
                return Err(error.into());
            }
        };
        self.reservation_id = None;
        Ok(finish_blob_outcome(&self.app, outcome).await)
    }

    async fn finish_s3_multipart(
        &mut self,
        multipart_id: String,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<BlobRef, AppError> {
        let s3 = self
            .app
            .files()
            .multipart()
            .ok_or_else(|| AppError::internal("missing S3 backend"))?;
        if !self.buffer.is_empty() {
            let _permit = self.app.upload_concurrency().acquire_s3_part().await?;
            let index = self.part_etags.len();
            let payload = Bytes::from(std::mem::take(&mut self.buffer));
            let len = u64::try_from(payload.len()).unwrap_or(u64::MAX);
            let etag = s3
                .put_part(&self.blob_path, &multipart_id, index, vec![payload])
                .await?;
            self.part_etags.push((etag, len));
        }
        let doom_at = now_millis().saturating_add(WRITING_GRACE_MILLIS);
        self.app
            .store()
            .mark_writing(&self.blob_path, doom_at)
            .await?;
        let etags: Vec<String> = self.part_etags.iter().map(|(e, _)| e.clone()).collect();
        let sizes: Vec<u64> = self.part_etags.iter().map(|(_, s)| *s).collect();
        if let Err(error) = s3
            .complete_multipart_with_sizes(&self.blob_path, &multipart_id, etags, Some(&sizes))
            .await
        {
            self.app
                .give_up_writing(&self.blob_path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        self.app
            .upload_concurrency()
            .unregister_sink_multipart(&multipart_id);
        self.multipart_id = None;
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(
                &self.blob_id,
                digest,
                size,
                res_id,
                self.limits.max_storage_bytes,
                attach,
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::Settled)
                    .await;
                return Err(error.into());
            }
        };
        self.reservation_id = None;
        Ok(finish_blob_outcome(&self.app, outcome).await)
    }

    async fn finish_local_long(
        &mut self,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
        attach: Option<CommitBlobFile<'_>>,
    ) -> Result<BlobRef, AppError> {
        let cap = self.limits.max_storage_bytes;
        let mut temp = self
            .local_temp
            .take()
            .ok_or_else(|| AppError::internal("missing local temp"))?;
        if !self.buffer.is_empty() {
            temp.file
                .write_all(&self.buffer)
                .await
                .map_err(|e| AppError::internal(format_args!("blob temp write: {e}")))?;
            self.buffer.clear();
        }
        temp.file
            .flush()
            .await
            .map_err(|e| AppError::internal(format_args!("blob temp flush: {e}")))?;
        drop(temp.file);
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, size, res_id, cap, attach)
            .await?
        {
            self.reservation_id = None;
            remove_local_file(&temp.path).await;
            return Ok(existing);
        }
        let doom_at = now_millis().saturating_add(WRITING_GRACE_MILLIS);
        self.app
            .store()
            .mark_writing(&self.blob_path, doom_at)
            .await?;
        let mut reader = File::open(&temp.path)
            .await
            .map_err(|e| AppError::internal(format_args!("blob temp open: {e}")))?;
        let write_res = self.app.files().write(&self.blob_path, &mut reader).await;
        drop(reader);
        remove_local_file(&temp.path).await;
        if let Err(error) = write_res {
            self.app
                .give_up_writing(&self.blob_path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(&self.blob_id, digest, size, res_id, cap, attach)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::Settled)
                    .await;
                return Err(error.into());
            }
        };
        self.reservation_id = None;
        Ok(finish_blob_outcome(&self.app, outcome).await)
    }

    pub(super) async fn abort_internal(&mut self, reason: UploadAbortReason) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.capture = None;
        self.buffer.clear();
        let app = self.app.clone();
        let blob_path = self.blob_path.clone();
        let multipart_id = self.multipart_id.take();
        let reservation_id = self.reservation_id.take();
        let local_path = self.local_temp.take().map(|t| t.path);
        // Run cleanup in a detached task so cancelling the caller's future mid-await
        // cannot drop S3 multipart abort, temp-file removal, or reservation release.
        let task = tokio::spawn(async move {
            cleanup_aborted_sink(
                &app,
                &blob_path,
                multipart_id.as_deref(),
                reservation_id.as_deref(),
                local_path.as_deref(),
                reason,
            )
            .await;
        });
        if let Err(error) = task.await {
            tracing::warn!(%error, "aborted streaming upload cleanup task failed");
        }
    }
}

/// Deletes any newly-completed duplicate object after commit and clears its doomed mark.
pub(crate) async fn finish_blob_outcome(app: &App, outcome: BlobCommitOutcome) -> BlobRef {
    if let Some(discard_path) = outcome.discard_path()
        && !app.remove_doomed_now(discard_path).await
    {
        tracing::warn!(
            path = discard_path,
            "post-commit delete of duplicate blob deferred to sweep"
        );
    }
    outcome.blob_ref().clone()
}

pub(super) async fn cleanup_aborted_sink(
    app: &App,
    blob_path: &str,
    multipart_id: Option<&str>,
    reservation_id: Option<&str>,
    local_path: Option<&std::path::Path>,
    reason: UploadAbortReason,
) {
    if let Some(mp_id) = multipart_id {
        if let Some(s3) = app.files().multipart()
            && let Err(error) = s3.abort_multipart(blob_path, mp_id).await
        {
            tracing::warn!(%error, path = blob_path, multipart_id = mp_id, "failed to abort S3 multipart");
        }
        app.upload_concurrency().unregister_sink_multipart(mp_id);
    }
    if let Some(path) = local_path {
        remove_local_file(path).await;
    }
    if let Some(res_id) = reservation_id
        && let Err(error) = app.store().release_storage_reservation(res_id).await
    {
        tracing::warn!(%error, reservation_id = res_id, "failed to release storage reservation");
    }
    app.metrics().upload_aborted(reason);
    tracing::info!(
        ?reason,
        path = blob_path,
        "aborted streaming upload and cleaned up"
    );
}

pub(super) fn abort_reason_for(error: &AppError) -> UploadAbortReason {
    match error.status() {
        413 => UploadAbortReason::PayloadTooLarge,
        507 => UploadAbortReason::QuotaFull,
        _ => UploadAbortReason::Error,
    }
}
