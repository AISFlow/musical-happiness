//! Finalization, deduplication settlement, and abort cleanup for [`StreamingBlobSink`].

use std::mem;

use bytes::Bytes;
use fvoci_model::{BlobRef, Sha256Digest};
use fvoci_store::{BlobAttach, BlobCommitOutcome, SettleReservation, StoreError};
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
use crate::storage::StorageError;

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
        let held = self.hold_all().await?;
        let store = self.app.store();
        let hit = match held {
            Held::Buffered if size == 0 => Some(store.commit_empty_blob(settle, attach).await?),
            Held::Buffered | Held::Spooled => {
                store
                    .commit_short_blob_hit(digest, size, settle, attach)
                    .await?
            }
            Held::Parts => None,
        };
        let blob = if let Some(blob) = hit {
            self.forget_held().await;
            blob
        } else {
            self.write_held(held).await?;
            let recorded = (self.app.store())
                .commit_uploaded_blob(&self.blob_id, digest, size, settle, attach)
                .await;
            let outcome = recorded_or_given_up(&self.app, &self.blob_path, recorded).await?;
            self.reservation_id = None;
            finish_blob_outcome(&self.app, outcome).await
        };
        Ok(SinkOutcome { blob })
    }

    /// Holds all of the sink's bytes where its earlier ones went: what the buffer holds is
    /// sent as the last part of the multipart upload, or written to the end of the
    /// temporary file, whose writer then closes. A sink of one part at most keeps it in
    /// the buffer.
    pub(super) async fn hold_all(&mut self) -> Result<Held, AppError> {
        if let Some(multipart_id) = self.multipart_id.clone() {
            if !self.buffer.is_empty() {
                self.put_part(&multipart_id).await?;
            }
            return Ok(Held::Parts);
        }
        let Some(temp) = self.local_temp.as_mut() else {
            return Ok(Held::Buffered);
        };
        // The path stays the sink's, for an abort to remove the file; the writer goes.
        let mut file = (temp.file.take()).ok_or_else(|| AppError::internal("blob temp closed"))?;
        if !self.buffer.is_empty() {
            file.write_all(&self.buffer)
                .await
                .map_err(|e| AppError::internal(format_args!("blob temp write: {e}")))?;
            self.buffer.clear();
        }
        file.flush()
            .await
            .map_err(|e| AppError::internal(format_args!("blob temp flush: {e}")))?;
        Ok(Held::Spooled)
    }

    /// Sends the buffer as the next part of the multipart upload `multipart_id`.
    pub(super) async fn put_part(&mut self, multipart_id: &str) -> Result<(), AppError> {
        let s3 = (self.app.files().multipart())
            .ok_or_else(|| AppError::internal("missing S3 backend"))?;
        let _permit = self.app.upload_concurrency().acquire_s3_part().await?;
        let index = self.part_etags.len();
        let payload = Bytes::from(mem::take(&mut self.buffer));
        let len = u64::try_from(payload.len()).unwrap_or(u64::MAX);
        let etag = s3
            .put_part(&self.blob_path, multipart_id, index, vec![payload])
            .await?;
        self.part_etags.push((etag, len));
        Ok(())
    }

    /// Writes the bytes [`Self::hold_all`] held to the blob's place, marked first as being
    /// written; a write that fails gives the place up. The temporary file is removed after;
    /// until it is gone an abort removes it, whatever fails.
    pub(super) async fn write_held(&mut self, held: Held) -> Result<(), AppError> {
        let doom_at = now_millis().saturating_add(WRITING_GRACE_MILLIS);
        let path = &self.blob_path;
        self.app.store().mark_writing(path, doom_at).await?;
        let written = match held {
            Held::Buffered => {
                let bytes = Bytes::from(mem::take(&mut self.buffer));
                self.app.files().put_bytes(path, bytes).await
            }
            Held::Parts => {
                let s3 = (self.app.files().multipart())
                    .ok_or_else(|| AppError::internal("missing S3 backend"))?;
                let multipart_id = (self.multipart_id.as_deref())
                    .ok_or_else(|| AppError::internal("missing multipart upload"))?;
                let (etags, sizes): (Vec<String>, Vec<u64>) =
                    self.part_etags.iter().cloned().unzip();
                let completed = s3
                    .complete_multipart_with_sizes(path, multipart_id, etags, Some(&sizes))
                    .await;
                if completed.is_ok() {
                    (self.app.upload_concurrency()).unregister_sink_multipart(multipart_id);
                    self.multipart_id = None;
                }
                completed
            }
            Held::Spooled => {
                let temp_path = (self.local_temp.as_ref().map(|temp| temp.path.clone()))
                    .ok_or_else(|| AppError::internal("missing local temp"))?;
                let mut reader = File::open(&temp_path)
                    .await
                    .map_err(|e| AppError::internal(format_args!("blob temp open: {e}")))?;
                let written = self.app.files().write(path, &mut reader).await;
                drop(reader);
                // Until it is gone the file stays the sink's, for an abort to try again.
                if remove_local_file(&temp_path).await {
                    self.local_temp = None;
                }
                written.map(drop)
            }
        };
        written_or_given_up(&self.app, path, written).await
    }

    /// Lets the bytes held go unwritten, a blob holding them already: the commit that
    /// found it settled the reservation, and the temporary file is removed.
    pub(super) async fn forget_held(&mut self) {
        self.reservation_id = None;
        self.buffer.clear();
        if let Some(temp) = self.local_temp.take() {
            drop(temp.file);
            remove_local_file(&temp.path).await;
        }
    }

    pub(super) async fn abort_internal(&mut self, reason: UploadAbortReason) {
        if self.finished {
            return;
        }
        self.finished = true;
        // Drop the large-upload concurrency slot immediately before any `.await` so slow
        // storage or DB cleanup cannot block concurrent large uploads.
        self.large_slot = None;
        self.capture = None;
        self.buffer.clear();
        let app = self.app.clone();
        let blob_path = self.blob_path.clone();
        let multipart_id = self.multipart_id.take();
        let reservation_id = self.reservation_id.take();
        let local_path = self.local_temp.take().map(|t| t.path);
        // Run local temp removal and quota reservation release in a tracked task so
        // cancelling the caller mid-await cannot drop them, while offloading slow S3
        // `AbortMultipartUpload` onto its own tracked task so it cannot delay 408/4xx.
        let task = self.app.spawn_tracked(async move {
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

/// Where an upload's bytes are once all of them are held, which says how they are written
/// and whether a blob already stored may hold them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// In memory, one part at most: written with one `PutObject`.
    Buffered,
    /// Sent as the parts of a multipart upload, which only wants completing: whether the
    /// same bytes are stored already is the commit's to find.
    Parts,
    /// Spooled whole to a local file.
    Spooled,
}

/// What a write to `path`, marked as being written, came to: one that failed gives the
/// place up as one the storage may have taken all the same ([`Written::Unsettled`]).
pub(crate) async fn written_or_given_up(
    app: &App,
    path: &str,
    written: Result<(), StorageError>,
) -> Result<(), AppError> {
    if written.is_err() {
        app.give_up_writing(path, Written::Unsettled).await;
    }
    written.map_err(AppError::from)
}

/// What the record of the object written to `path` came to: one that failed gives the
/// place up as the store's error tells ([`Written::of_store_error`]).
pub(crate) async fn recorded_or_given_up<T>(
    app: &App,
    path: &str,
    recorded: Result<T, StoreError>,
) -> Result<T, StoreError> {
    if let Err(error) = &recorded {
        app.give_up_writing(path, Written::of_store_error(error))
            .await;
    }
    recorded
}

pub(super) async fn cleanup_aborted_sink(
    app: &App,
    blob_path: &str,
    multipart_id: Option<&str>,
    reservation_id: Option<&str>,
    local_path: Option<&std::path::Path>,
    reason: UploadAbortReason,
) {
    if let Some(path) = local_path {
        remove_local_file(path).await;
    }
    if let Some(res_id) = reservation_id
        && let Err(error) = app.store().release_storage_reservation(res_id).await
    {
        tracing::warn!(%error, reservation_id = res_id, "failed to release storage reservation");
    }
    if let Some(mp_id) = multipart_id {
        let bg_app = app.clone();
        let bg_path = blob_path.to_owned();
        let bg_mp = mp_id.to_owned();
        app.spawn_tracked(async move {
            if let Some(s3) = bg_app.files().multipart()
                && let Err(error) = s3.abort_multipart(&bg_path, &bg_mp).await
            {
                tracing::warn!(
                    %error,
                    path = bg_path,
                    multipart_id = bg_mp,
                    "failed to abort S3 multipart"
                );
            }
            bg_app
                .upload_concurrency()
                .unregister_sink_multipart(&bg_mp);
        });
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
