//! TUS v1.0.0 `PATCH` persistence and final zero-re-read blob deduplication commit.

use bytes::Bytes;
use fvoci_model::{
    BLOB_PART_BYTES, BlobRef, CleanFilename, FileRecord, Sha256Digest, UploadPartEtag, new_id,
};
use fvoci_store::TusPatchAdvance;
use sha2::Digest as _;
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt as _;

use super::patch::{CompletedTusFile, TusPatchOutcome, TusStreamState};
use crate::app::App;
use crate::app::blob_sink::finish_blob_outcome;
use crate::app::files::{
    StoredTextExtraction, apply_text_extraction, extract_captured_upload, stored_extension,
};
use crate::app::upload_limits::{remove_local_file, serialize_sha256};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::{
    CaptureSpill, ExtractedText, ExtractionClass, MAX_EXTRACT_INPUT_BYTES, extraction_class,
};

impl TusStreamState<'_> {
    pub(super) async fn commit(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        if let Some(mut file) = self.import_file.take() {
            file.flush()
                .await
                .map_err(|e| AppError::internal(format_args!("tus import flush: {e}")))?;
            drop(file);
            let advance = TusPatchAdvance {
                offset: self.new_offset,
                sha256_state: Some(serialize_sha256(&self.hasher)),
                multipart_id: String::new(),
                part_etags: Vec::new(),
                staged_tail_bytes: 0,
                closed_at: None,
            };
            self.app
                .store()
                .advance_tus_patch(&self.upload.id, self.upload.offset, &advance)
                .await?;
            lease.disarm();
            return Ok(TusPatchOutcome {
                offset: self.new_offset,
                expires_at: self.upload.expires_at,
                completed_file: None,
            });
        }
        if self.new_offset < self.upload.size {
            return self.commit_intermediate(lease).await;
        }
        self.commit_final_file(lease).await
    }

    async fn commit_intermediate(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        let tail_path = self.app.tus_tail_path(&self.upload.id);
        let tail_len = i64::try_from(self.buffer.len()).unwrap_or(0);
        if self.buffer.is_empty() {
            remove_local_file(&tail_path).await;
        } else {
            if let Some(parent) = tail_path.parent() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|e| AppError::internal(format_args!("tus tail dir: {e}")))?;
            }
            let tmp = tail_path.with_extension("tmp");
            fs::write(&tmp, &self.buffer)
                .await
                .map_err(|e| AppError::internal(format_args!("tus tail write: {e}")))?;
            fs::rename(&tmp, &tail_path)
                .await
                .map_err(|e| AppError::internal(format_args!("tus tail rename: {e}")))?;
        }
        let mp_for_unregister = self
            .created_uncommitted_multipart
            .then(|| self.multipart_id.clone());
        let advance = TusPatchAdvance {
            offset: self.new_offset,
            sha256_state: Some(serialize_sha256(&self.hasher)),
            multipart_id: self.multipart_id.clone(),
            part_etags: std::mem::take(&mut self.part_etags),
            staged_tail_bytes: tail_len,
            closed_at: None,
        };
        self.app
            .store()
            .advance_tus_patch(&self.upload.id, self.upload.offset, &advance)
            .await?;
        self.created_uncommitted_multipart = false;
        if let Some(mp_id) = mp_for_unregister {
            self.app
                .upload_concurrency()
                .unregister_sink_multipart(&mp_id);
        }
        lease.disarm();
        Ok(TusPatchOutcome {
            offset: self.new_offset,
            expires_at: self.upload.expires_at,
            completed_file: None,
        })
    }

    async fn commit_final_file(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        let filename = CleanFilename::parse(&self.upload.name)
            .map_err(|e| AppError::internal(format_args!("stored TUS filename invalid: {e}")))?;
        let extension = stored_extension(filename.as_str());
        let stored_name = format!("{}{extension}", new_secret());
        let part_i64 = i64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);

        // Extract searchable text BEFORE moving `self.buffer` into storage so completion
        // performs ZERO post-upload S3 `GET` (Class B) re-reads.
        let extraction = self.extract_text_without_reread(&extension, part_i64).await;

        let digest = Sha256Digest::from(<[u8; 32]>::from(self.hasher.clone().finalize()));
        let blob_id = self
            .upload
            .blob_id
            .as_deref()
            .ok_or_else(|| AppError::internal("file upload missing blob_id"))?;
        let res_id = self
            .upload
            .reservation_id
            .as_deref()
            .ok_or_else(|| AppError::internal("file upload missing reservation_id"))?;
        let cap = self.app.file_limits().await?.max_storage_bytes;

        let blob: BlobRef = if self.upload.size <= part_i64 {
            self.finalize_short_blob(blob_id, digest, res_id, cap)
                .await?
        } else if self.app.files().multipart().is_some() {
            self.finalize_s3_multipart_blob(blob_id, digest, res_id, cap)
                .await?
        } else {
            self.finalize_local_long_blob(blob_id, digest, res_id, cap)
                .await?
        };
        remove_local_file(&self.app.tus_tail_path(&self.upload.id)).await;
        remove_local_file(&self.app.tus_local_path(&self.upload.id)).await;

        let mut record = FileRecord {
            id: new_id(),
            container_id: self.upload.container_id.clone(),
            stored_name: stored_name.clone(),
            name: filename.as_str().to_owned(),
            extension,
            size: self.upload.size,
            path: blob.path(),
            created_at: now_millis(),
            updated_at: None,
            version: 1,
            created_by: self.upload.user_id.clone(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: Some(blob.blob_id.clone()),
        };
        apply_text_extraction(&mut record, extraction);
        if let Err(error) = self
            .app
            .store()
            .record_blob_file(&record, Some(&self.upload.id))
            .await
        {
            if let Ok(Some(path)) = self
                .app
                .store()
                .release_unattached_blob(&blob.blob_id, blob.size)
                .await
                && let Err(del_err) = self.app.files().delete(&path).await
            {
                tracing::warn!(%del_err, path, "failed to delete released unattached blob");
            }
            let _ = self.app.store().delete_upload(&self.upload.id).await;
            lease.disarm();
            return Err(error.into());
        }
        lease.disarm();
        Ok(TusPatchOutcome {
            offset: self.new_offset,
            expires_at: self.upload.expires_at,
            completed_file: Some(CompletedTusFile {
                file_id: stored_name,
                name: record.name,
            }),
        })
    }

    async fn extract_text_without_reread(
        &self,
        extension: &str,
        part_i64: i64,
    ) -> StoredTextExtraction {
        let size = u64::try_from(self.upload.size.max(0)).unwrap_or(u64::MAX);
        if extraction_class(extension) == ExtractionClass::NoText {
            return StoredTextExtraction::Completed(ExtractedText::EMPTY);
        }
        if self.upload.size <= part_i64 {
            let mut spill =
                CaptureSpill::with_declared_len(self.app.config().tmp_dir(), Some(size));
            spill.observe(&self.buffer);
            return extract_captured_upload(spill.into_captured()).await;
        }
        if size > u64::try_from(MAX_EXTRACT_INPUT_BYTES).unwrap_or(u64::MAX) {
            return StoredTextExtraction::Completed(ExtractedText {
                text: String::new(),
                truncated: extraction_class(extension) == ExtractionClass::Document,
            });
        }
        // > 10 MiB and <= 32 MiB candidate docs defer to lazy extraction on demand so TUS
        // completion never issues a post-upload Class B storage GET.
        StoredTextExtraction::TransientFailure
    }

    async fn finalize_short_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res_id: &str,
        cap: i64,
    ) -> Result<BlobRef, AppError> {
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, self.upload.size, res_id, cap)
            .await?
        {
            self.buffer.clear();
            return Ok(existing);
        }
        let doom_at = now_millis().saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
        let payload = Bytes::from(std::mem::take(&mut self.buffer));
        self.app
            .files()
            .put_bytes(&self.upload.path, payload)
            .await?;
        let outcome = self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, res_id, cap)
            .await?;
        Ok(finish_blob_outcome(self.app, outcome).await)
    }

    async fn finalize_s3_multipart_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res_id: &str,
        cap: i64,
    ) -> Result<BlobRef, AppError> {
        let s3 = self
            .app
            .files()
            .multipart()
            .ok_or_else(|| AppError::internal("S3 backend missing"))?;
        if !self.buffer.is_empty() {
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
        }
        let doom_at = now_millis().saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
        let etags: Vec<String> = self.part_etags.iter().map(|p| p.etag.clone()).collect();
        let sizes: Vec<u64> = self.part_etags.iter().map(|p| p.size).collect();
        s3.complete_multipart_with_sizes(
            &self.upload.path,
            &self.multipart_id,
            etags,
            Some(&sizes),
        )
        .await?;
        if self.created_uncommitted_multipart {
            self.app
                .upload_concurrency()
                .unregister_sink_multipart(&self.multipart_id);
            self.created_uncommitted_multipart = false;
        }
        let outcome = self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, res_id, cap)
            .await?;
        Ok(finish_blob_outcome(self.app, outcome).await)
    }

    async fn finalize_local_long_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res_id: &str,
        cap: i64,
    ) -> Result<BlobRef, AppError> {
        if let Some(mut file) = self.local_file.take() {
            if !self.buffer.is_empty() {
                file.write_all(&self.buffer)
                    .await
                    .map_err(|e| AppError::internal(format_args!("tus local tail: {e}")))?;
                self.buffer.clear();
            }
            file.flush()
                .await
                .map_err(|e| AppError::internal(format_args!("tus local flush: {e}")))?;
        }
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, self.upload.size, res_id, cap)
            .await?
        {
            return Ok(existing);
        }
        let doom_at = now_millis().saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
        let mut reader = File::open(self.app.tus_local_path(&self.upload.id))
            .await
            .map_err(|e| AppError::internal(format_args!("tus local open: {e}")))?;
        self.app
            .files()
            .write(&self.upload.path, &mut reader)
            .await?;
        let outcome = self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, res_id, cap)
            .await?;
        Ok(finish_blob_outcome(self.app, outcome).await)
    }
}

/// Ensures `uploads.patching` is released if a `PATCH` aborts, fails checksum, or disconnects.
pub(super) struct PatchLeaseGuard {
    app: App,
    upload_id: String,
    active: bool,
}

impl PatchLeaseGuard {
    pub(super) fn new(app: App, upload_id: String) -> Self {
        Self {
            app,
            upload_id,
            active: true,
        }
    }

    pub(super) fn disarm(&mut self) {
        self.active = false;
    }

    pub(super) async fn release_now(&mut self) {
        if self.active {
            self.active = false;
            if let Err(error) = self.app.store().release_tus_patch(&self.upload_id).await {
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
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Err(error) = app.store().release_tus_patch(&upload_id).await {
                    tracing::warn!(%error, upload_id, "failed to release TUS patch lease on drop");
                }
            });
        }
    }
}

impl Drop for TusStreamState<'_> {
    fn drop(&mut self) {
        if !self.created_uncommitted_multipart || self.multipart_id.is_empty() {
            return;
        }
        let app = self.app.clone();
        let path = self.upload.path.clone();
        let mp_id = std::mem::take(&mut self.multipart_id);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Some(s3) = app.files().multipart()
                    && let Err(error) = s3.abort_multipart(&path, &mp_id).await
                {
                    tracing::warn!(%error, path, multipart_id = mp_id, "failed to abort uncommitted TUS multipart");
                }
                app.upload_concurrency().unregister_sink_multipart(&mp_id);
            });
        }
    }
}

pub(super) async fn open_seekable_file(
    path: &std::path::Path,
    offset: u64,
) -> Result<File, AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(|e| AppError::internal(format_args!("tus staging dir: {e}")))?;
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging open: {e}")))?;
    file.set_len(offset)
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging trunc: {e}")))?;
    tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(offset))
        .await
        .map_err(|e| AppError::internal(format_args!("tus staging seek: {e}")))?;
    Ok(file)
}
