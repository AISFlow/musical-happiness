//! Finalization, deduplication settlement, and abort cleanup for [`StreamingBlobSink`].

use bytes::Bytes;
use fvoci_model::{BlobRef, Sha256Digest};
use fvoci_store::{BlobAttach, BlobCommitOutcome, SettleReservation};
use sha2::Digest as _;
use tokio::fs::File;
use tokio::io::AsyncWriteExt as _;

use super::{SinkOutcome, StagedBlobOutcome, StreamingBlobSink};
use crate::app::App;
use crate::app::files::extract_captured_upload;
use crate::app::loose_objects::{WRITING_GRACE_MILLIS, Written};
use crate::app::upload_limits::remove_local_file;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::file_text::CapturedUpload;
use crate::metrics::UploadAbortReason;

/// What the commit of a sink's blob does with the sink's storage reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reservation {
    /// Settled in the commit: the blob's bytes count as used from then on.
    Settle,
    /// Left holding the blob's bytes after the commit, for the caller to settle with the
    /// blob's `files` row or to release with the blob ([`StreamingBlobSink::finish_held`]).
    Hold,
}

/// A blob committed by [`StreamingBlobSink::finish_held`], whose reservation still holds
/// its bytes: the caller's, with the blob's reference, to settle or give up.
pub(in crate::app) struct HeldBlob {
    /// The committed blob and the text extracted from it.
    pub(in crate::app) outcome: StagedBlobOutcome,
    /// The reservation that holds the blob's bytes.
    pub(in crate::app) reservation_id: String,
    /// The organization's storage cap the reservation was taken under, to settle it within.
    pub(in crate::app) cap: i64,
}

impl StreamingBlobSink {
    /// Finalizes the upload as [`Self::finish_staged`] does, but leaves the sink's storage
    /// reservation holding the bytes rather than counting them as used: for a caller that
    /// writes the blob's `files` row in a later transaction and settles the reservation
    /// in it (`Store::commit_exported_card_file`), so that the organization's counters,
    /// even recomputed from its rows in between, never lose the bytes. The blob's
    /// reference and the reservation are the caller's from here (`Store::release_held_blob`
    /// gives both up).
    ///
    /// # Errors
    ///
    /// Returns `507 storage_full` or storage/database errors; aborts cleanly on error.
    pub(in crate::app) async fn finish_held(mut self) -> Result<HeldBlob, AppError> {
        let reservation_id = self
            .reservation_id
            .clone()
            .ok_or_else(|| AppError::internal("blob sink already finalized"))?;
        let captured = match self.capture.take() {
            Some(spill) => spill.into_captured().await,
            None => CapturedUpload::NotCandidate,
        };
        let extraction = extract_captured_upload(&self.app, captured).await;
        match self.finish_inner(None, Reservation::Hold).await {
            Ok(outcome) => {
                self.finished = true;
                let blob = outcome.blob;
                let outcome = StagedBlobOutcome { blob, extraction };
                Ok(HeldBlob {
                    outcome,
                    reservation_id,
                    cap: self.limits.max_storage_bytes,
                })
            }
            Err(error) => {
                let reason = abort_reason_for(&error);
                self.abort_internal(reason).await;
                Err(error)
            }
        }
    }

    /// Finalizes the upload for a staged import's file `file_id`, returning both the
    /// committed deduplicated [`BlobRef`] and bounded extracted search text without
    /// inserting a `files` row yet. The reference is listed for the file, to be taken by
    /// the import's transaction or given back from `release_after` on, which the import
    /// may put later while it goes on.
    ///
    /// # Errors
    ///
    /// Returns `507 storage_full` or storage/database errors; aborts cleanly on error.
    pub(in crate::app) async fn finish_staged(
        mut self,
        file_id: &str,
        release_after: i64,
    ) -> Result<StagedBlobOutcome, AppError> {
        let captured = match self.capture.take() {
            Some(spill) => spill.into_captured().await,
            None => CapturedUpload::NotCandidate,
        };
        let extraction = extract_captured_upload(&self.app, captured).await;
        let staged = BlobAttach::Staged {
            file_id,
            release_after,
        };
        match self.finish_inner(Some(staged), Reservation::Settle).await {
            Ok(outcome) => {
                self.finished = true;
                let blob = outcome.blob;
                Ok(StagedBlobOutcome { blob, extraction })
            }
            Err(error) => {
                let reason = abort_reason_for(&error);
                self.abort_internal(reason).await;
                Err(error)
            }
        }
    }

    pub(super) async fn finish_inner(
        &mut self,
        attach: Option<BlobAttach<'_>>,
        reservation: Reservation,
    ) -> Result<SinkOutcome, AppError> {
        let res_id = self
            .reservation_id
            .clone()
            .ok_or_else(|| AppError::internal("blob sink already finalized"))?;
        let settle = (reservation == Reservation::Settle)
            .then(|| SettleReservation::new(&res_id, self.limits.max_storage_bytes));
        let digest = Sha256Digest::from(<[u8; 32]>::from(self.hasher.clone().finalize()));
        let size = i64::try_from(self.total_written)
            .map_err(|_| AppError::internal("upload size overflow"))?;
        let blob = if self.multipart_id.is_none() && self.local_temp.is_none() {
            self.finish_short(digest, size, settle, attach).await?
        } else if let Some(mp_id) = self.multipart_id.clone() {
            self.finish_s3_multipart(mp_id, digest, size, settle, attach)
                .await?
        } else {
            self.finish_local_long(digest, size, settle, attach).await?
        };
        Ok(SinkOutcome { blob })
    }

    async fn finish_short(
        &mut self,
        digest: Sha256Digest,
        size: i64,
        settle: Option<SettleReservation<'_>>,
        attach: Option<BlobAttach<'_>>,
    ) -> Result<BlobRef, AppError> {
        if size == 0 {
            let blob = self.app.store().commit_empty_blob(settle, attach).await?;
            self.reservation_id = None;
            self.buffer.clear();
            return Ok(blob);
        }
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, size, settle, attach)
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
            .commit_uploaded_blob(&self.blob_id, digest, size, settle, attach)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::of_store_error(&error))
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
        settle: Option<SettleReservation<'_>>,
        attach: Option<BlobAttach<'_>>,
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
            .commit_uploaded_blob(&self.blob_id, digest, size, settle, attach)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::of_store_error(&error))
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
        settle: Option<SettleReservation<'_>>,
        attach: Option<BlobAttach<'_>>,
    ) -> Result<BlobRef, AppError> {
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
            .commit_short_blob_hit(digest, size, settle, attach)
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
            .commit_uploaded_blob(&self.blob_id, digest, size, settle, attach)
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::of_store_error(&error))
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
