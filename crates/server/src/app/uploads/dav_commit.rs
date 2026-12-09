//! Final atomic TUS v1.0.0 completion path for WebDAV (`UploadPurpose::Dav`): attaches
//! deduplicated or freshly uploaded blobs directly to `dav_nodes` inside the same
//! transaction that settles the storage reservation and closes the upload session.

use bytes::Bytes;
use fvoci_model::dav::{DavGuardReach, DavGuardTarget, DavWriteGuard};
use fvoci_model::{BLOB_PART_BYTES, Sha256Digest, UploadPartEtag};
use fvoci_store::dav::{CommitDavShortHit, CommitDavUploaded, PutDavOutcome};
use fvoci_store::{CompleteTusUpload, StoreError};
use sha2::Digest as _;
use tokio::fs::File;
use tokio::io::AsyncWriteExt as _;

use super::PatchLeaseGuard;
use super::patch::{TusPatchOutcome, TusStreamState};
use crate::app::blob_sink::cleanup_dav_outcome;
use crate::app::dav::DavWriteError;
use crate::app::loose_objects::Written;
use crate::app::upload_limits::remove_local_file;
use crate::auth::now_millis;
use crate::error::AppError;

/// Where a TUS commit settles, when, and what it checks again with the tree held.
#[derive(Clone, Copy)]
struct DavCommitAt<'a> {
    res_id: &'a str,
    cap: i64,
    now: i64,
    guard: DavWriteGuard<'a>,
}

/// A store failure of a TUS commit, a refusal of its guard as TUS answers it.
fn commit_failed(error: StoreError) -> AppError {
    DavWriteError::from(error).into_app_error()
}

impl TusStreamState<'_> {
    pub(super) async fn commit_final_dav(
        mut self,
        lease: &mut PatchLeaseGuard,
    ) -> Result<TusPatchOutcome, AppError> {
        let part_i64 = i64::try_from(BLOB_PART_BYTES).unwrap_or(10 * 1024 * 1024);
        let mut final_hasher = self.part_hasher.clone();
        final_hasher.update(&self.buffer);
        let digest = Sha256Digest::from(<[u8; 32]>::from(final_hasher.finalize()));
        let blob_id = self
            .upload
            .blob_id
            .as_deref()
            .ok_or_else(|| AppError::internal("dav upload missing blob_id"))?;
        let res_id = self
            .upload
            .reservation_id
            .as_deref()
            .ok_or_else(|| AppError::internal("dav upload missing reservation_id"))?;
        // The tree the request was let write, the only one the upload goes into.
        let root_id = lease
            .dav_root
            .clone()
            .ok_or_else(|| AppError::internal("dav upload patched with no root"))?;
        let cap = self.app.file_limits().await?.max_storage_bytes;
        let now = now_millis();
        // The request checked the locks of the target before it sent the last bytes: a
        // lock another account took since stops the commit, the uploader's own do not.
        let tokens: Vec<String> = (self.app)
            .list_locks_blocking_dav_target(&self.upload.container_id, &self.upload.name, now)
            .await?
            .into_iter()
            .filter(|lock| lock.owner_user_id == self.upload.user_id)
            .map(|lock| lock.token)
            .collect();
        let targets = [DavGuardTarget {
            root_id: &root_id,
            node_id: None,
            parent_id: Some(&self.upload.container_id),
            name: &self.upload.name,
            membership: false,
            reach: DavGuardReach::Place,
            seen_etag: None,
        }];
        let guard = DavWriteGuard {
            user_id: &self.upload.user_id,
            tokens: &tokens,
            targets: &targets,
            now,
        };
        let at = DavCommitAt {
            res_id,
            cap,
            now,
            guard,
        };
        let outcome = if self.upload.size <= part_i64 {
            self.finalize_dav_short(blob_id, digest, at).await?
        } else if self.app.files().multipart().is_some() {
            self.finalize_dav_s3_multipart(blob_id, digest, at).await?
        } else {
            self.finalize_dav_local_long(blob_id, digest, at).await?
        };
        cleanup_dav_outcome(self.app, &outcome).await;
        if let Some(old_lease) = self.upload.tail_lease.as_deref() {
            remove_local_file(&self.app.tus_tail_path(&self.upload.id, old_lease)).await;
        }
        remove_local_file(&self.app.tus_local_path(&self.upload.id)).await;
        lease.disarm();
        Ok(TusPatchOutcome {
            offset: self.new_offset,
            expires_at: self.upload.expires_at,
            completed_file: None,
            completed_dav_etag: Some(outcome.node.etag),
        })
    }

    async fn finalize_dav_short(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        at: DavCommitAt<'_>,
    ) -> Result<PutDavOutcome, AppError> {
        let DavCommitAt {
            res_id,
            cap,
            now,
            guard,
        } = at;
        let complete = CompleteTusUpload {
            upload_id: &self.upload.id,
            patch_lease: &self.lease,
            expected_offset: self.upload.offset,
            completed_at: now,
        };
        if let Some(outcome) = self
            .app
            .store()
            .commit_dav_short_blob_hit(CommitDavShortHit {
                parent_id: &self.upload.container_id,
                name: &self.upload.name,
                content_type: &self.upload.content_type,
                actor_id: &self.upload.user_id,
                mtime: self.upload.client_mtime,
                sha256: digest,
                size: self.upload.size,
                reservation_id: res_id,
                cap,
                complete_upload: Some(complete),
                guard,
            })
            .await
            .map_err(commit_failed)?
        {
            self.buffer.clear();
            return Ok(outcome);
        }
        let doom_at = now.saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
        let payload = Bytes::from(std::mem::take(&mut self.buffer));
        if let Err(error) = self.app.files().put_bytes(&self.upload.path, payload).await {
            self.app
                .give_up_writing(&self.upload.path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        self.commit_dav_written(blob_id, digest, at).await
    }

    async fn finalize_dav_s3_multipart(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        at: DavCommitAt<'_>,
    ) -> Result<PutDavOutcome, AppError> {
        let now = at.now;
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
        let doom_at = now.saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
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
        self.commit_dav_written(blob_id, digest, at).await
    }

    async fn finalize_dav_local_long(
        &mut self,
        blob_id: &str,
        digest: Sha256Digest,
        at: DavCommitAt<'_>,
    ) -> Result<PutDavOutcome, AppError> {
        let DavCommitAt {
            res_id,
            cap,
            now,
            guard,
        } = at;
        self.app
            .assert_tus_lease_held(&self.upload.id, &self.lease)
            .await?;
        if let Some(mut file) = self.local_file.take() {
            if !self.buffer.is_empty() {
                file.write_all(&self.buffer)
                    .await
                    .map_err(|e| AppError::internal(format_args!("tus dav local tail: {e}")))?;
                self.buffer.clear();
            }
            file.flush()
                .await
                .map_err(|e| AppError::internal(format_args!("tus dav local flush: {e}")))?;
        }
        let complete = CompleteTusUpload {
            upload_id: &self.upload.id,
            patch_lease: &self.lease,
            expected_offset: self.upload.offset,
            completed_at: now,
        };
        if let Some(outcome) = self
            .app
            .store()
            .commit_dav_short_blob_hit(CommitDavShortHit {
                parent_id: &self.upload.container_id,
                name: &self.upload.name,
                content_type: &self.upload.content_type,
                actor_id: &self.upload.user_id,
                mtime: self.upload.client_mtime,
                sha256: digest,
                size: self.upload.size,
                reservation_id: res_id,
                cap,
                complete_upload: Some(complete),
                guard,
            })
            .await
            .map_err(commit_failed)?
        {
            return Ok(outcome);
        }
        let doom_at = now.saturating_add(self.app.config().uploads.expiration_millis());
        self.app
            .store()
            .mark_writing(&self.upload.path, doom_at)
            .await?;
        let mut reader = File::open(self.app.tus_local_path(&self.upload.id))
            .await
            .map_err(|e| AppError::internal(format_args!("tus dav local open: {e}")))?;
        if let Err(error) = self.app.files().write(&self.upload.path, &mut reader).await {
            self.app
                .give_up_writing(&self.upload.path, Written::Unsettled)
                .await;
            return Err(error.into());
        }
        self.commit_dav_written(blob_id, digest, at).await
    }

    async fn commit_dav_written(
        &self,
        blob_id: &str,
        digest: Sha256Digest,
        at: DavCommitAt<'_>,
    ) -> Result<PutDavOutcome, AppError> {
        let DavCommitAt {
            res_id,
            cap,
            now,
            guard,
        } = at;
        match self
            .app
            .store()
            .commit_dav_uploaded_blob(CommitDavUploaded {
                parent_id: &self.upload.container_id,
                name: &self.upload.name,
                content_type: &self.upload.content_type,
                actor_id: &self.upload.user_id,
                mtime: self.upload.client_mtime,
                new_blob_id: blob_id,
                sha256: digest,
                size: self.upload.size,
                reservation_id: res_id,
                cap,
                complete_upload: Some(CompleteTusUpload {
                    upload_id: &self.upload.id,
                    patch_lease: &self.lease,
                    expected_offset: self.upload.offset,
                    completed_at: now,
                }),
                guard,
            })
            .await
        {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.app
                    .give_up_writing(&self.upload.path, Written::Settled)
                    .await;
                Err(commit_failed(error))
            }
        }
    }
}
