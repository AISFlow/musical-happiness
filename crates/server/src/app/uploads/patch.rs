//! TUS v1.0.0 `PATCH` execution with PG18 `SELECT ... FOR UPDATE`, `460 Checksum Mismatch`
//! pre-flush verification, strict `10 MiB` Cloudflare R2 equal non-trailing part re-chunking,
//! and persisted incremental `Sha256` state.

use std::path::Path;

use bytes::Bytes;
use futures_util::{Stream, StreamExt as _};
use fvoci_model::{BLOB_PART_BYTES, Sha256Digest, Upload, UploadPartEtag, UploadPurpose};
use sha2::{Digest as _, Sha256};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::STALE_PATCH_LEASE_MILLIS;
use super::commit::{PatchLeaseGuard, open_seekable_file};
use crate::app::App;
use crate::app::upload_limits::{LargeUploadSlot, deserialize_sha256, remove_local_file};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing};

/// File record created when the final TUS `PATCH` completes a file upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedTusFile {
    /// Stored file identifier (`files.name`, returned in `Fvoci-File-Id`).
    pub file_id: String,
    /// Normalized display filename (`CleanFilename`).
    pub name: String,
}

/// Result of applying one TUS `PATCH` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TusPatchOutcome {
    /// New committed `Upload-Offset`.
    pub offset: i64,
    /// Session expiration timestamp (`Upload-Expires`).
    pub expires_at: i64,
    /// Populated when `offset == size` for a `file` upload.
    pub completed_file: Option<CompletedTusFile>,
}

/// Verified `PATCH` payload buffered in RAM (`<= 10 MiB`) or spooled to disk (`> 10 MiB`).
enum VerifiedBody {
    InMemory(Vec<u8>),
    SpooledFile { path: std::path::PathBuf },
}

impl App {
    /// Applies a TUS v1.0.0 `PATCH` (or `creation-with-upload` inline body) to `upload_id`.
    ///
    /// Serializes concurrent `PATCH` calls via PG18 `SELECT ... FOR UPDATE`, returns `409`
    /// on offset mismatch or concurrent `PATCH`, verifies `Upload-Checksum` (`460`) BEFORE
    /// flushing any S3 part or advancing `Upload-Offset`, and re-chunks bytes into strictly
    /// `10,485,760`-byte non-trailing S3 `UploadPart`s with at most one `< 10 MiB` tail.
    ///
    /// # Errors
    ///
    /// Returns `404`, `409`, `413`, `429` (`Retry-After`), `460`, `507`, or `500`.
    pub async fn patch_tus_upload<S, E>(
        &self,
        upload_id: &str,
        user_id: &str,
        expected_offset: i64,
        declared_len: Option<u64>,
        expected_checksum: Option<Sha256Digest>,
        body_stream: S,
    ) -> Result<TusPatchOutcome, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let now = now_millis();
        let stale_before = now.saturating_sub(STALE_PATCH_LEASE_MILLIS);
        let upload = self
            .store()
            .begin_tus_patch(upload_id, user_id, expected_offset, now, stale_before)
            .await
            .or_missing("upload")?;
        let mut lease = PatchLeaseGuard::new(self.clone(), upload.id.clone());
        self.check_tus_patch_limits(&upload, user_id, declared_len, &mut lease)
            .await?;
        let remaining = u64::try_from(upload.size.saturating_sub(upload.offset)).unwrap_or(0);
        let _large_slot = self.acquire_tus_large_slot(&upload, &mut lease).await?;
        let result = if let Some(expected_sha) = expected_checksum {
            match self
                .verify_checksum_before_flush(&upload, remaining, expected_sha, body_stream)
                .await
            {
                Ok(verified) => {
                    self.apply_verified_body(&upload, verified, &mut lease)
                        .await
                }
                Err(error) => Err(error),
            }
        } else {
            self.apply_unverified_stream(&upload, remaining, body_stream, &mut lease)
                .await
        };
        if let Err(ref error) = result {
            if error.status() == 413 {
                lease.disarm();
                let _ = self
                    .abort_tus_upload(
                        &upload.id,
                        user_id,
                        crate::metrics::UploadAbortReason::PayloadTooLarge,
                    )
                    .await;
            } else {
                lease.release_now().await;
            }
        }
        result
    }

    async fn check_tus_patch_limits(
        &self,
        upload: &Upload,
        user_id: &str,
        declared_len: Option<u64>,
        lease: &mut PatchLeaseGuard,
    ) -> Result<(), AppError> {
        let remaining = u64::try_from(upload.size.saturating_sub(upload.offset)).unwrap_or(0);
        let refusal = if upload.purpose == UploadPurpose::File {
            let limits = self.file_limits().await?;
            if u64::try_from(upload.size).unwrap_or(0) > limits.largest_file {
                Some(limits.file_too_large())
            } else if declared_len.is_some_and(|len| len > remaining) {
                Some(patch_overflow_error(upload))
            } else {
                None
            }
        } else if declared_len.is_some_and(|len| len > remaining) {
            Some(patch_overflow_error(upload))
        } else {
            None
        };
        if let Some(err) = refusal {
            lease.disarm();
            let _ = self
                .abort_tus_upload(
                    &upload.id,
                    user_id,
                    crate::metrics::UploadAbortReason::PayloadTooLarge,
                )
                .await;
            return Err(err);
        }
        Ok(())
    }

    async fn acquire_tus_large_slot(
        &self,
        upload: &Upload,
        lease: &mut PatchLeaseGuard,
    ) -> Result<Option<LargeUploadSlot>, AppError> {
        let part_i64 = i64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        if upload.size <= part_i64 {
            return Ok(None);
        }
        match self
            .upload_concurrency()
            .try_acquire_large(self.store().tenant().org_id().as_deref())
        {
            Ok(slot) => Ok(Some(slot)),
            Err(error) => {
                lease.release_now().await;
                Err(error)
            }
        }
    }

    async fn verify_checksum_before_flush<S, E>(
        &self,
        upload: &Upload,
        remaining: u64,
        expected: Sha256Digest,
        mut stream: S,
    ) -> Result<VerifiedBody, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let mut hasher = Sha256::new();
        let mut received = 0_u64;
        let mut mem: Vec<u8> = Vec::new();
        let mut spool: Option<(std::path::PathBuf, File)> = None;

        while let Some(item) = tokio::time::timeout(super::PART_IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| AppError::bad_request("upload timed out waiting for data"))?
        {
            let chunk = item.map_err(|e| AppError::bad_request(format_args!("body read: {e}")))?;
            if chunk.is_empty() {
                continue;
            }
            received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if received > remaining {
                cleanup_spool(&mut spool).await;
                return Err(patch_overflow_error(upload));
            }
            hasher.update(&chunk);
            if let Some((_, ref mut file)) = spool {
                file.write_all(&chunk)
                    .await
                    .map_err(|e| AppError::internal(format_args!("verify spool write: {e}")))?;
            } else if mem.len().saturating_add(chunk.len()) <= BLOB_PART_BYTES {
                mem.extend_from_slice(&chunk);
            } else {
                spool = Some(self.open_verify_spool(&upload.id, &mut mem, &chunk).await?);
            }
        }
        let actual = Sha256Digest::from(<[u8; 32]>::from(hasher.finalize()));
        if actual != expected {
            cleanup_spool(&mut spool).await;
            return Err(AppError::checksum_mismatch(
                "Upload-Checksum SHA-256 digest did not match the received bytes",
            ));
        }
        match spool {
            Some((path, mut file)) => {
                file.flush()
                    .await
                    .map_err(|e| AppError::internal(format_args!("verify spool flush: {e}")))?;
                drop(file);
                Ok(VerifiedBody::SpooledFile { path })
            }
            None => Ok(VerifiedBody::InMemory(mem)),
        }
    }

    async fn open_verify_spool(
        &self,
        upload_id: &str,
        mem: &mut Vec<u8>,
        chunk: &[u8],
    ) -> Result<(std::path::PathBuf, File), AppError> {
        let path = self.tus_verify_path(upload_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| AppError::internal(format_args!("verify spool dir: {e}")))?;
        }
        let mut file = File::create(&path)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool create: {e}")))?;
        file.write_all(mem)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool flush: {e}")))?;
        file.write_all(chunk)
            .await
            .map_err(|e| AppError::internal(format_args!("verify spool write: {e}")))?;
        *mem = Vec::new();
        Ok((path, file))
    }

    async fn apply_verified_body(
        &self,
        upload: &Upload,
        verified: VerifiedBody,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        let mut state = TusStreamState::open(self, upload).await?;
        let feed = match &verified {
            VerifiedBody::InMemory(bytes) => state.write(bytes).await,
            VerifiedBody::SpooledFile { path } => feed_file_into_state(&mut state, path).await,
        };
        if let VerifiedBody::SpooledFile { path } = &verified {
            remove_local_file(path).await;
        }
        feed?;
        state.commit(lease).await
    }

    async fn apply_unverified_stream<S, E>(
        &self,
        upload: &Upload,
        remaining: u64,
        mut stream: S,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let mut state = TusStreamState::open(self, upload).await?;
        let mut received = 0_u64;
        while let Some(item) = tokio::time::timeout(super::PART_IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| AppError::bad_request("upload timed out waiting for data"))?
        {
            let chunk = item.map_err(|e| AppError::bad_request(format_args!("body read: {e}")))?;
            if chunk.is_empty() {
                continue;
            }
            received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if received > remaining {
                return Err(patch_overflow_error(upload));
            }
            state.write(&chunk).await?;
        }
        state.commit(lease).await
    }
}

async fn cleanup_spool(spool: &mut Option<(std::path::PathBuf, File)>) {
    if let Some((path, file)) = spool.take() {
        drop(file);
        remove_local_file(&path).await;
    }
}

fn patch_overflow_error(upload: &Upload) -> AppError {
    let limit = u64::try_from(upload.size.max(0)).unwrap_or(0);
    AppError::too_large(
        format_args!("PATCH body exceeds declared Upload-Length of {limit} bytes"),
        limit,
    )
}

async fn feed_file_into_state(state: &mut TusStreamState<'_>, path: &Path) -> Result<(), AppError> {
    let mut file = File::open(path)
        .await
        .map_err(|e| AppError::internal(format_args!("open verified spool: {e}")))?;
    let mut buf = vec![0_u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| AppError::internal(format_args!("read verified spool: {e}")))?;
        if n == 0 {
            break;
        }
        state.write(&buf[..n]).await?;
    }
    Ok(())
}

/// Resumable per-`PATCH` stream processor enforcing the exact `BLOB_PART_BYTES` R2 invariant.
pub(super) struct TusStreamState<'a> {
    pub(super) app: &'a App,
    pub(super) upload: &'a Upload,
    pub(super) hasher: Sha256,
    pub(super) new_offset: i64,
    pub(super) buffer: Vec<u8>,
    pub(super) multipart_id: String,
    /// True if this `PATCH` created `multipart_id` and has not persisted or completed it yet.
    pub(super) created_uncommitted_multipart: bool,
    pub(super) part_etags: Vec<UploadPartEtag>,
    pub(super) import_file: Option<File>,
    pub(super) local_file: Option<File>,
}

impl<'a> TusStreamState<'a> {
    async fn open(app: &'a App, upload: &'a Upload) -> Result<Self, AppError> {
        let hasher = match &upload.sha256_state {
            Some(bytes) => deserialize_sha256(bytes)?,
            None => Sha256::new(),
        };
        let mut buffer = Vec::new();
        let mut import_file = None;
        let mut local_file = None;
        if upload.purpose == UploadPurpose::Import {
            let offset = u64::try_from(upload.offset.max(0)).unwrap_or(0);
            import_file = Some(open_seekable_file(&app.tus_import_path(&upload.id), offset).await?);
        } else if upload.staged_tail_bytes > 0 {
            buffer = fs::read(&app.tus_tail_path(&upload.id))
                .await
                .map_err(|e| AppError::internal(format_args!("read TUS residual tail: {e}")))?;
            let expected = usize::try_from(upload.staged_tail_bytes).unwrap_or(0);
            if buffer.len() != expected {
                return Err(AppError::internal(format_args!(
                    "TUS residual tail length mismatch ({} != {expected})",
                    buffer.len()
                )));
            }
        }
        let part_i64 = i64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        if upload.purpose == UploadPurpose::File
            && upload.size > part_i64
            && app.files().multipart().is_none()
        {
            let committed = u64::try_from(
                upload
                    .offset
                    .saturating_sub(upload.staged_tail_bytes)
                    .max(0),
            )
            .unwrap_or(0);
            local_file =
                Some(open_seekable_file(&app.tus_local_path(&upload.id), committed).await?);
        }
        Ok(Self {
            app,
            upload,
            hasher,
            new_offset: upload.offset,
            buffer,
            multipart_id: upload.multipart_id.clone(),
            created_uncommitted_multipart: false,
            part_etags: upload.part_etags.clone(),
            import_file,
            local_file,
        })
    }

    async fn write(&mut self, mut chunk: &[u8]) -> Result<(), AppError> {
        if let Some(file) = &mut self.import_file {
            self.hasher.update(chunk);
            file.write_all(chunk)
                .await
                .map_err(|e| AppError::internal(format_args!("tus import write: {e}")))?;
            self.new_offset = self
                .new_offset
                .saturating_add(i64::try_from(chunk.len()).unwrap_or(i64::MAX));
            return Ok(());
        }
        let part_i64 = i64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        let is_multipart_eligible = self.upload.size > part_i64;
        while !chunk.is_empty() {
            let take = (BLOB_PART_BYTES - self.buffer.len()).min(chunk.len());
            let slice = &chunk[..take];
            self.hasher.update(slice);
            self.buffer.extend_from_slice(slice);
            self.new_offset = self
                .new_offset
                .saturating_add(i64::try_from(take).unwrap_or(i64::MAX));
            chunk = &chunk[take..];
            if self.buffer.len() == BLOB_PART_BYTES && is_multipart_eligible {
                self.flush_full_10mib_part().await?;
            }
        }
        Ok(())
    }

    async fn flush_full_10mib_part(&mut self) -> Result<(), AppError> {
        debug_assert_eq!(
            self.buffer.len(),
            BLOB_PART_BYTES,
            "non-trailing TUS R2 part must be exactly BLOB_PART_BYTES"
        );
        if let Some(s3) = self.app.files().multipart() {
            if self.multipart_id.is_empty() {
                let id = s3.create_multipart(&self.upload.path).await?;
                self.app.upload_concurrency().register_sink_multipart(&id);
                self.multipart_id = id;
                self.created_uncommitted_multipart = true;
            }
            let _permit = self.app.upload_concurrency().acquire_s3_part().await?;
            let index = self.part_etags.len();
            let payload = Bytes::from(std::mem::take(&mut self.buffer));
            let size = u64::try_from(payload.len()).unwrap_or(u64::MAX);
            let etag = s3
                .put_part(&self.upload.path, &self.multipart_id, index, vec![payload])
                .await?;
            self.part_etags.push(UploadPartEtag {
                part_number: index + 1,
                etag,
                size,
            });
        } else if let Some(file) = &mut self.local_file {
            file.write_all(&self.buffer)
                .await
                .map_err(|e| AppError::internal(format_args!("tus local write: {e}")))?;
            self.buffer.clear();
        }
        Ok(())
    }
}
