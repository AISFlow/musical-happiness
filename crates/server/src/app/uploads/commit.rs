//! TUS v1.0.0 `PATCH` persistence and final atomic zero-re-read blob deduplication commit.

use bytes::Bytes;
use fvoci_model::{
    BLOB_PART_BYTES, BlobRef, CleanFilename, FileRecord, Sha256Digest, UploadPartEtag,
    UploadPurpose, new_id,
};
use fvoci_store::{BlobAttach, CompleteTusUpload, SettleReservation, TusPatchAdvance};
use sha2::{Digest as _, Sha256};
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt as _;

use super::PatchLeaseGuard;
use super::patch::{CompletedTusFile, TusPatchOutcome, TusStreamState};
use crate::app::blob_sink::finish_blob_outcome;
use crate::app::files::{
    StoredTextExtraction, apply_text_extraction, extract_captured_upload, stored_extension,
};
use crate::app::loose_objects::{WRITE_SETTLE_MILLIS, Written};
use crate::app::upload_limits::{remove_local_file, serialize_sha256};
use crate::app::uploads::extraction_without_capture;
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::AppError;
use crate::file_text::CaptureSpill;

impl TusStreamState<'_> {
    pub(super) async fn flush_full_10mib_part(&mut self) -> Result<(), AppError> {
        debug_assert_eq!(
            self.buffer.len(),
            BLOB_PART_BYTES,
            "non-trailing TUS R2 part must be exactly BLOB_PART_BYTES"
        );
        self.app
            .assert_tus_lease_held(&self.upload.id, &self.lease)
            .await?;
        self.part_hasher.update(&self.buffer);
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
                sha256_state: Some(serialize_sha256(&self.part_hasher)),
                multipart_id: String::new(),
                part_etags: Vec::new(),
                staged_tail_bytes: 0,
                tail_lease: None,
                tail_sha256: None,
                closed_at: None,
            };
            self.app
                .store()
                .advance_tus_patch(&self.upload.id, &self.lease, self.upload.offset, &advance)
                .await?;
            lease.disarm();
            return Ok(TusPatchOutcome {
                offset: self.new_offset,
                expires_at: self.upload.expires_at,
                completed_file: None,
                completed_dav_etag: None,
            });
        }
        if self.new_offset < self.upload.size {
            return self.commit_intermediate(lease).await;
        }
        if self.upload.purpose == UploadPurpose::Dav {
            return self.commit_final_dav(lease).await;
        }
        self.commit_final_file(lease).await
    }

    async fn commit_intermediate(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        if let Some(mut file) = self.local_file.take() {
            file.flush()
                .await
                .map_err(|e| AppError::internal(format_args!("tus local flush: {e}")))?;
        }
        let tail_len = i64::try_from(self.buffer.len()).unwrap_or(0);
        let (staged_path, tail_lease, tail_sha256) = if self.buffer.is_empty() {
            (None, None, None)
        } else {
            let tail_path = self.app.tus_tail_path(&self.upload.id, &self.lease);
            if let Some(parent) = tail_path.parent() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|e| AppError::internal(format_args!("tus tail dir: {e}")))?;
            }
            let tmp = tail_path.with_extension("tmp");
            fs::write(&tmp, &self.buffer)
                .await
                .map_err(|e| AppError::internal(format_args!("tus tail write: {e}")))?;
            if let Err(err) = fs::rename(&tmp, &tail_path).await {
                remove_local_file(&tmp).await;
                return Err(AppError::internal(format_args!("tus tail rename: {err}")));
            }
            let digest = Sha256Digest::from(<[u8; 32]>::from(Sha256::digest(&self.buffer)));
            (Some(tail_path), Some(self.lease.clone()), Some(digest))
        };
        let mp_for_unregister = self
            .created_uncommitted_multipart
            .then(|| self.multipart_id.clone());
        let advance = TusPatchAdvance {
            offset: self.new_offset,
            sha256_state: Some(serialize_sha256(&self.part_hasher)),
            multipart_id: self.multipart_id.clone(),
            part_etags: std::mem::take(&mut self.part_etags),
            staged_tail_bytes: tail_len,
            tail_lease,
            tail_sha256,
            closed_at: None,
        };
        if let Err(error) = self
            .app
            .store()
            .advance_tus_patch(&self.upload.id, &self.lease, self.upload.offset, &advance)
            .await
        {
            // Fenced loser removes only its own staged tail; never touches the winner's tail.
            if let Some(path) = staged_path {
                remove_local_file(&path).await;
            }
            return Err(error.into());
        }
        self.created_uncommitted_multipart = false;
        if let Some(mp_id) = mp_for_unregister {
            self.app
                .upload_concurrency()
                .unregister_sink_multipart(&mp_id);
        }
        if let Some(old_lease) = self.upload.tail_lease.as_deref()
            && old_lease != self.lease
        {
            remove_local_file(&self.app.tus_tail_path(&self.upload.id, old_lease)).await;
        }
        lease.disarm();
        Ok(TusPatchOutcome {
            offset: self.new_offset,
            expires_at: self.upload.expires_at,
            completed_file: None,
            completed_dav_etag: None,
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

        // Extract searchable text before moving `self.buffer` into storage (zero S3 GET).
        let extraction = self.extract_text_without_reread(&extension).await;

        let mut final_hasher = self.part_hasher.clone();
        final_hasher.update(&self.buffer);
        let digest = Sha256Digest::from(<[u8; 32]>::from(final_hasher.finalize()));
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
        let res = SettleReservation::new(res_id, cap);
        let now = now_millis();

        let mut record = FileRecord {
            id: new_id(),
            container_id: self.upload.container_id.clone(),
            stored_name: stored_name.clone(),
            name: filename.as_str().to_owned(),
            extension,
            size: self.upload.size,
            path: self.upload.path.clone(),
            created_at: now,
            updated_at: None,
            version: 1,
            created_by: self.upload.user_id.clone(),
            search_text: String::new(),
            search_text_extracted: false,
            search_text_truncated: false,
            blob_id: Some(blob_id.to_owned()),
        };
        apply_text_extraction(&mut record, extraction);
        let patch_lease = self.lease.clone();
        let attach = BlobAttach::File {
            file: &record,
            complete_upload: Some(CompleteTusUpload {
                upload_id: &self.upload.id,
                patch_lease: &patch_lease,
                expected_offset: self.upload.offset,
                completed_at: now,
            }),
        };

        let _blob: BlobRef = if self.upload.size <= part_i64 {
            self.finalize_short_blob(blob_id, digest, res, attach)
                .await?
        } else if self.app.files().multipart().is_some() {
            self.finalize_s3_multipart_blob(blob_id, digest, res, attach)
                .await?
        } else {
            self.finalize_local_long_blob(blob_id, digest, res, attach)
                .await?
        };
        if let Some(old_lease) = self.upload.tail_lease.as_deref() {
            remove_local_file(&self.app.tus_tail_path(&self.upload.id, old_lease)).await;
        }
        remove_local_file(&self.app.tus_local_path(&self.upload.id)).await;
        lease.disarm();
        Ok(TusPatchOutcome {
            offset: self.new_offset,
            expires_at: self.upload.expires_at,
            completed_file: Some(CompletedTusFile {
                file_id: stored_name,
                name: record.name,
            }),
            completed_dav_etag: None,
        })
    }

    /// The text of the file, read from the bytes the last `PATCH` holds when the file is
    /// of one part; a longer one is read when it is asked for, so that TUS completion
    /// never issues a post-upload storage `GET` ([`extraction_without_capture`]).
    async fn extract_text_without_reread(&self, extension: &str) -> StoredTextExtraction {
        if let Some(settled) = extraction_without_capture(extension, self.upload.size) {
            return settled;
        }
        let size = u64::try_from(self.upload.size.max(0)).unwrap_or(u64::MAX);
        let mut spill = CaptureSpill::with_declared_len(self.app.config().tmp_dir(), Some(size));
        spill.observe(&self.buffer).await;
        extract_captured_upload(self.app, spill.into_captured().await).await
    }

    /// Marks the upload's place as being written, for the write that completes it. A
    /// write of an earlier request that failed left the place marked for removal an
    /// hour on, for what the storage may have taken with its answer lost. The place is
    /// this upload's alone, and its row keeps the housekeeping from the object, so that
    /// mark is taken off first and the write is sent again: what the earlier one left
    /// is then the write done, if it is what is sent
    /// ([`crate::storage::FileBackend::put_bytes`]). Should the new mark fail, what was
    /// left is unmarked: the comparison of the storage with the records takes it once
    /// the upload is gone.
    pub(super) async fn mark_place(&self) -> Result<(), AppError> {
        let (store, now) = (self.app.store(), now_millis());
        let left_by = now.saturating_add(WRITE_SETTLE_MILLIS);
        store
            .forget_doomed_object(&self.upload.path, left_by)
            .await?;
        let doom_at = now.saturating_add(self.app.config().uploads.expiration_millis());
        store.mark_writing(&self.upload.path, doom_at).await?;
        Ok(())
    }

    async fn finalize_short_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res: SettleReservation<'_>,
        attach: BlobAttach<'_>,
    ) -> Result<BlobRef, AppError> {
        if let Some(existing) = self
            .app
            .store()
            .commit_short_blob_hit(digest, self.upload.size, Some(res), Some(attach))
            .await?
        {
            self.buffer.clear();
            return Ok(existing);
        }
        self.mark_place().await?;
        let payload = Bytes::from(std::mem::take(&mut self.buffer));
        if let Err(error) = self.app.files().put_bytes(&self.upload.path, payload).await {
            self.app
                .give_up_writing(&self.upload.path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, Some(res), Some(attach))
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let written = Written::of_store_error(&error);
                self.app.give_up_writing(&self.upload.path, written).await;
                return Err(error.into());
            }
        };
        Ok(finish_blob_outcome(self.app, outcome).await)
    }

    async fn finalize_s3_multipart_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res: SettleReservation<'_>,
        attach: BlobAttach<'_>,
    ) -> Result<BlobRef, AppError> {
        self.app
            .assert_tus_lease_held(&self.upload.id, &self.lease)
            .await?;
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
        self.mark_place().await?;
        let etags: Vec<String> = self.part_etags.iter().map(|p| p.etag.clone()).collect();
        let sizes: Vec<u64> = self.part_etags.iter().map(|p| p.size).collect();
        if let Err(error) = s3
            .complete_multipart_with_sizes(
                &self.upload.path,
                &self.multipart_id,
                etags,
                Some(&sizes),
            )
            .await
        {
            self.app
                .give_up_writing(&self.upload.path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        if self.created_uncommitted_multipart {
            self.app
                .upload_concurrency()
                .unregister_sink_multipart(&self.multipart_id);
            self.created_uncommitted_multipart = false;
        }
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, Some(res), Some(attach))
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let written = Written::of_store_error(&error);
                self.app.give_up_writing(&self.upload.path, written).await;
                return Err(error.into());
            }
        };
        Ok(finish_blob_outcome(self.app, outcome).await)
    }

    async fn finalize_local_long_blob(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        res: SettleReservation<'_>,
        attach: BlobAttach<'_>,
    ) -> Result<BlobRef, AppError> {
        self.app
            .assert_tus_lease_held(&self.upload.id, &self.lease)
            .await?;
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
            .commit_short_blob_hit(digest, self.upload.size, Some(res), Some(attach))
            .await?
        {
            return Ok(existing);
        }
        self.mark_place().await?;
        let mut reader = File::open(self.app.tus_local_path(&self.upload.id))
            .await
            .map_err(|e| AppError::internal(format_args!("tus local open: {e}")))?;
        if let Err(error) = self.app.files().write(&self.upload.path, &mut reader).await {
            self.app
                .give_up_writing(&self.upload.path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        let outcome = match self
            .app
            .store()
            .commit_uploaded_blob(blob_id, digest, self.upload.size, Some(res), Some(attach))
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let written = Written::of_store_error(&error);
                self.app.give_up_writing(&self.upload.path, written).await;
                return Err(error.into());
            }
        };
        Ok(finish_blob_outcome(self.app, outcome).await)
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
