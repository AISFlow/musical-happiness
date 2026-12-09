//! Unified constant-memory streaming blob sink (`StreamingBlobSink`) shared by HTTP
//! single-request uploads, TUS v1.0.0, and WebDAV `PUT`:
//! - Holds at most one bounded [`BLOB_PART_BYTES`] (`10,485,760` B) buffer per upload;
//!   `<= 10 MiB` bypasses multipart, `> 10 MiB` emits equal `10 MiB` non-trailing parts.
//! - Tracks incremental SHA-256, atomic storage reservation, and content deduplication,
//!   and cleans up multipart/temp/reservation on drop.

mod cover;
mod dav;
mod finalize;

pub(crate) use self::cover::CoverPlace;
pub use self::dav::DavPutTarget;
pub(crate) use self::dav::cleanup_dav_outcome;

use std::path::PathBuf;

use bytes::Bytes;
use fvoci_model::{BLOB_PART_BYTES, BlobKey, BlobRef, CleanFilename, FileRecord, new_id};
use fvoci_store::BlobAttach;
use sha2::{Digest as _, Sha256};
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt as _;

pub(super) use self::finalize::HeldBlob;
pub(crate) use self::finalize::finish_blob_outcome;
use self::finalize::{Reservation, abort_reason_for, cleanup_aborted_sink};
use super::App;
use super::files::{
    StoredTextExtraction, apply_text_extraction, extract_captured_upload, stored_extension,
};
use super::plans::FileLimits;
use super::upload_limits::LargeUploadSlot;
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::{CaptureSpill, CapturedUpload};
use crate::metrics::UploadAbortReason;

/// Minimum incremental reservation growth step for undeclared-length streams (1 MiB).
const UNDECLARED_RESERVE_STEP: u64 = 1024 * 1024;

/// Whether [`StreamingBlobSink`] should spill extractable document bytes for text search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobCapture {
    /// Capture supported document formats to `tmp_dir` for post-upload text extraction.
    Enabled,
    /// Skip text capture (raw binary or already-captured paths).
    Disabled,
}

/// Result returned by [`StreamingBlobSink::finish`].
#[derive(Debug)]
pub struct SinkOutcome {
    /// Committed, deduplicated organization blob reference (`blobs/{blob_id}`).
    pub blob: BlobRef,
}

/// Result returned by [`StreamingBlobSink::finish_staged`] for atomic multi-file imports.
pub(super) struct StagedBlobOutcome {
    /// Committed, deduplicated organization blob reference (`blobs/{blob_id}`).
    pub(super) blob: BlobRef,
    /// Bounded extracted searchable text from the streamed bytes.
    pub(super) extraction: StoredTextExtraction,
}

struct LocalTempStream {
    path: PathBuf,
    file: File,
}

/// Constant-memory streaming writer for one upload into `blobs/{uuid}`.
pub struct StreamingBlobSink {
    app: App,
    limits: FileLimits,
    declared_len: Option<u64>,
    blob_id: String,
    blob_path: String,
    reservation_id: Option<String>,
    reserved_bytes: u64,
    /// The bytes of the file the upload replaces, which its commit gives back before it
    /// counts the new ones: the reservation covers only what the upload adds to them.
    replaced: u64,
    total_written: u64,
    buffer: Vec<u8>,
    hasher: Sha256,
    capture: Option<CaptureSpill>,
    large_slot: Option<LargeUploadSlot>,
    multipart_id: Option<String>,
    part_etags: Vec<(String, u64)>,
    local_temp: Option<LocalTempStream>,
    finished: bool,
}

impl std::fmt::Debug for StreamingBlobSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamingBlobSink")
            .field("blob_id", &self.blob_id)
            .field("total_written", &self.total_written)
            .finish_non_exhaustive()
    }
}

impl StreamingBlobSink {
    /// Opens a streaming blob sink, enforcing effective `max_file_bytes`, large-upload
    /// concurrency caps, and atomic storage reservation before reading any byte.
    ///
    /// # Errors
    ///
    /// Returns `413`, `429` (with `Retry-After`), `507 storage_full`, or store errors.
    pub async fn begin(
        app: App,
        declared_len: Option<u64>,
        capture_mode: BlobCapture,
    ) -> Result<Self, AppError> {
        Self::begin_replacing(app, declared_len, capture_mode, 0).await
    }

    /// As [`Self::begin`], for an upload that replaces a file of `replaced` bytes, whose
    /// commit gives them back before it counts the new ones (as a WebDAV `PUT` over a
    /// file does): the reservation, before any byte is read, is of what the upload adds,
    /// so that a file saved again near the storage cap fits as it did. The commit checks
    /// the cap again with what it finds.
    ///
    /// # Errors
    ///
    /// As [`Self::begin`].
    pub async fn begin_replacing(
        app: App,
        declared_len: Option<u64>,
        capture_mode: BlobCapture,
        replaced: u64,
    ) -> Result<Self, AppError> {
        let limits = app.file_limits().await?;
        let part_u64 = u64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        if declared_len.is_some_and(|len| len > limits.largest_file) {
            return Err(limits.file_too_large());
        }
        let large_slot = if declared_len.is_some_and(|len| len > part_u64) {
            Some(
                app.upload_concurrency()
                    .try_acquire_large(app.store().tenant().org_id().as_deref())?,
            )
        } else {
            None
        };
        let initial_reserve = declared_len.unwrap_or(0).saturating_sub(replaced);
        let initial_i64 = i64::try_from(initial_reserve).unwrap_or(i64::MAX);
        let expires_at = now_millis().saturating_add(app.config().uploads.expiration_millis());
        let reservation = app
            .store()
            .reserve_storage(initial_i64, limits.max_storage_bytes, expires_at)
            .await?;
        let blob_id = new_id();
        let blob_path = BlobKey::for_id(&blob_id);
        let capture = (capture_mode == BlobCapture::Enabled)
            .then(|| CaptureSpill::with_declared_len(app.config().tmp_dir(), declared_len));
        Ok(Self {
            app,
            limits,
            declared_len,
            blob_id,
            blob_path,
            reservation_id: Some(reservation.id),
            reserved_bytes: initial_reserve,
            replaced,
            total_written: 0,
            buffer: Vec::new(),
            hasher: Sha256::new(),
            capture,
            large_slot,
            multipart_id: None,
            part_etags: Vec::new(),
            local_temp: None,
            finished: false,
        })
    }

    /// Attaches a pre-acquired large-upload concurrency slot (from `Content-Length` > 10 MiB).
    pub(crate) fn set_large_slot(&mut self, slot: Option<LargeUploadSlot>) {
        if self.large_slot.is_none() {
            self.large_slot = slot;
        }
    }

    /// Streams `chunk` into the bounded `10 MiB` buffer, enforcing `max_file_bytes` at the
    /// first byte over the ceiling and flushing exact `10,485,760`-byte non-trailing parts.
    ///
    /// # Errors
    ///
    /// Returns `413`, `507 storage_full`, `429` (`Retry-After`), or `500`; aborts on error.
    pub async fn write(&mut self, mut chunk: &[u8]) -> Result<(), AppError> {
        while !chunk.is_empty() {
            if self.buffer.len() == BLOB_PART_BYTES
                && let Err(error) = self.flush_full_non_trailing_part().await
            {
                let reason = abort_reason_for(&error);
                self.abort_internal(reason).await;
                return Err(error);
            }
            let take_len = (BLOB_PART_BYTES - self.buffer.len()).min(chunk.len());
            let next_total = self
                .total_written
                .saturating_add(u64::try_from(take_len).unwrap_or(u64::MAX));
            if next_total > self.limits.largest_file {
                self.abort_internal(UploadAbortReason::PayloadTooLarge)
                    .await;
                return Err(self.limits.file_too_large());
            }
            if let Some(declared) = self.declared_len
                && next_total > declared
            {
                self.abort_internal(UploadAbortReason::Error).await;
                return Err(AppError::bad_request("upload exceeded declared length"));
            }
            if let Err(error) = self.ensure_reserved(next_total).await {
                let reason = abort_reason_for(&error);
                self.abort_internal(reason).await;
                return Err(error);
            }
            let slice = &chunk[..take_len];
            self.hasher.update(slice);
            if let Some(capture) = &mut self.capture {
                capture.observe(slice).await;
            }
            if self.buffer.is_empty() && self.buffer.capacity() == 0 {
                let cap = self
                    .declared_len
                    .map_or(take_len, |d| usize::try_from(d).unwrap_or(BLOB_PART_BYTES))
                    .max(take_len)
                    .min(BLOB_PART_BYTES);
                self.buffer.reserve_exact(cap);
            }
            self.buffer.extend_from_slice(slice);
            self.total_written = next_total;
            chunk = &chunk[take_len..];
        }
        Ok(())
    }

    /// Finalizes the upload, deduplicating against `blobs` and settling the reservation.
    ///
    /// # Errors
    ///
    /// Returns `507 storage_full` or storage/database errors; aborts cleanly on error.
    pub async fn finish(self) -> Result<SinkOutcome, AppError> {
        self.finish_recording(None).await
    }

    /// Finalizes the upload and records `attach` (the cover of a catalog entry) in the
    /// same transaction as the blob's deduplication and the settlement of its
    /// reservation: no reference is ever counted without what holds it.
    ///
    /// # Errors
    ///
    /// Returns `404` if what `attach` names is gone, `507 storage_full`, or
    /// storage/database errors; aborts cleanly on error.
    pub(crate) async fn finish_attached(
        self,
        attach: BlobAttach<'_>,
    ) -> Result<SinkOutcome, AppError> {
        self.finish_recording(Some(attach)).await
    }

    async fn finish_recording(
        mut self,
        attach: Option<BlobAttach<'_>>,
    ) -> Result<SinkOutcome, AppError> {
        let result = self.finish_inner(attach, Reservation::Settle).await;
        if let Err(error) = result {
            let reason = abort_reason_for(&error);
            self.abort_internal(reason).await;
            return Err(error);
        }
        self.finished = true;
        result
    }

    /// Finalizes the upload for staged imports, returning both the committed deduplicated
    /// [`BlobRef`] and bounded extracted search text without inserting a `files` row yet.
    ///
    /// # Errors
    ///
    /// Returns `507 storage_full` or storage/database errors; aborts cleanly on error.
    pub(super) async fn finish_staged(mut self) -> Result<StagedBlobOutcome, AppError> {
        let captured = match self.capture.take() {
            Some(spill) => spill.into_captured().await,
            None => CapturedUpload::NotCandidate,
        };
        let extraction = extract_captured_upload(captured).await;
        let result = self.finish_inner(None, Reservation::Settle).await;
        match result {
            Ok(outcome) => {
                self.finished = true;
                Ok(StagedBlobOutcome {
                    blob: outcome.blob,
                    extraction,
                })
            }
            Err(error) => {
                let reason = abort_reason_for(&error);
                self.abort_internal(reason).await;
                Err(error)
            }
        }
    }

    /// Finalizes the upload and records its `files` row inside the same atomic database
    /// transaction as blob deduplication/insertion and quota settlement, eliminating any
    /// crash or error leak window between blob commit and file attachment.
    ///
    /// # Errors
    ///
    /// Returns `404` if `container_id` is gone, `507 storage_full`, or storage/DB errors.
    pub async fn finish_file(
        mut self,
        container_id: &str,
        filename: &CleanFilename,
        user_id: &str,
    ) -> Result<String, AppError> {
        let captured = match self.capture.take() {
            Some(spill) => spill.into_captured().await,
            None => CapturedUpload::NotCandidate,
        };
        let extraction = extract_captured_upload(captured).await;
        let extension = stored_extension(filename.as_str());
        let stored_name = format!("{}{extension}", new_secret());
        let mut record = FileRecord {
            id: new_id(),
            container_id: container_id.to_owned(),
            stored_name: stored_name.clone(),
            name: filename.as_str().to_owned(),
            extension,
            size: i64::try_from(self.total_written)
                .map_err(|_| AppError::internal("upload size overflow"))?,
            path: self.blob_path.clone(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: user_id.to_owned(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: None,
        };
        apply_text_extraction(&mut record, extraction);
        let attach = BlobAttach::File {
            file: &record,
            complete_upload: None,
        };
        let result = self.finish_inner(Some(attach), Reservation::Settle).await;
        if let Err(error) = result {
            let reason = abort_reason_for(&error);
            self.abort_internal(reason).await;
            return Err(error);
        }
        self.finished = true;
        Ok(stored_name)
    }

    /// Explicitly aborts the upload, releasing the reservation and cleaning up parts/files.
    pub async fn abort(mut self) {
        self.abort_internal(UploadAbortReason::Error).await;
    }

    /// Aborts with a specific metric reason.
    pub(crate) async fn abort_with_reason(mut self, reason: UploadAbortReason) {
        self.abort_internal(reason).await;
    }

    async fn ensure_reserved(&mut self, written: u64) -> Result<(), AppError> {
        let needed_total = written.saturating_sub(self.replaced);
        if needed_total <= self.reserved_bytes {
            return Ok(());
        }
        let Some(res_id) = self.reservation_id.as_deref() else {
            return Err(AppError::internal("missing active storage reservation"));
        };
        let shortfall = needed_total - self.reserved_bytes;
        let part_u64 = u64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        let batch = if self.reserved_bytes >= UNDECLARED_RESERVE_STEP {
            part_u64
        } else {
            UNDECLARED_RESERVE_STEP
        };
        let room = self.limits.largest_file.saturating_sub(self.reserved_bytes);
        let step = shortfall.max(batch).min(room.max(shortfall));
        let step_i64 = i64::try_from(step).unwrap_or(i64::MAX);
        match self
            .app
            .store()
            .grow_storage_reservation(res_id, step_i64, self.limits.max_storage_bytes)
            .await
        {
            Ok(_) => {
                self.reserved_bytes = self.reserved_bytes.saturating_add(step);
                Ok(())
            }
            Err(fvoci_store::StoreError::StorageFull { .. }) if step > shortfall => {
                let exact_i64 = i64::try_from(shortfall).unwrap_or(i64::MAX);
                self.app
                    .store()
                    .grow_storage_reservation(res_id, exact_i64, self.limits.max_storage_bytes)
                    .await?;
                self.reserved_bytes = self.reserved_bytes.saturating_add(shortfall);
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn flush_full_non_trailing_part(&mut self) -> Result<(), AppError> {
        debug_assert_eq!(
            self.buffer.len(),
            BLOB_PART_BYTES,
            "non-trailing R2 part must be exactly BLOB_PART_BYTES"
        );
        if self.large_slot.is_none() {
            self.large_slot = Some(
                self.app
                    .upload_concurrency()
                    .try_acquire_large(self.app.store().tenant().org_id().as_deref())?,
            );
        }
        if let Some(s3) = self.app.files().multipart() {
            let multipart_id = if let Some(id) = &self.multipart_id {
                id.clone()
            } else {
                let id = s3.create_multipart(&self.blob_path).await?;
                self.app.upload_concurrency().register_sink_multipart(&id);
                self.multipart_id = Some(id.clone());
                id
            };
            let _permit = self.app.upload_concurrency().acquire_s3_part().await?;
            let index = self.part_etags.len();
            let payload = Bytes::from(std::mem::take(&mut self.buffer));
            let len = u64::try_from(payload.len()).unwrap_or(u64::MAX);
            let etag = s3
                .put_part(&self.blob_path, &multipart_id, index, vec![payload])
                .await?;
            self.part_etags.push((etag, len));
            self.buffer.reserve_exact(BLOB_PART_BYTES);
        } else {
            let chunk = std::mem::take(&mut self.buffer);
            let temp = self.ensure_local_temp().await?;
            temp.file
                .write_all(&chunk)
                .await
                .map_err(|error| AppError::internal(format_args!("blob temp write: {error}")))?;
            self.buffer = chunk;
            self.buffer.clear();
        }
        Ok(())
    }

    async fn ensure_local_temp(&mut self) -> Result<&mut LocalTempStream, AppError> {
        if self.local_temp.is_none() {
            let dir = self.app.config().tmp_dir().join("blob-streams");
            fs::create_dir_all(&dir)
                .await
                .map_err(|error| AppError::internal(format_args!("blob temp dir: {error}")))?;
            let path = dir.join(format!("{}.part", self.blob_id));
            let file = File::create(&path)
                .await
                .map_err(|error| AppError::internal(format_args!("blob temp file: {error}")))?;
            self.local_temp = Some(LocalTempStream { path, file });
        }
        Ok(self.local_temp.as_mut().expect("just initialized"))
    }
}

impl Drop for StreamingBlobSink {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.capture = None;
        let app = self.app.clone();
        let blob_path = std::mem::take(&mut self.blob_path);
        let multipart_id = self.multipart_id.take();
        let reservation_id = self.reservation_id.take();
        let local_path = self.local_temp.take().map(|t| t.path);
        if multipart_id.is_none() && reservation_id.is_none() && local_path.is_none() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                cleanup_aborted_sink(
                    &app,
                    &blob_path,
                    multipart_id.as_deref(),
                    reservation_id.as_deref(),
                    local_path.as_deref(),
                    UploadAbortReason::ClientDisconnect,
                )
                .await;
            });
        }
    }
}
