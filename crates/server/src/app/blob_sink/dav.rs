//! Atomic WebDAV `PUT` finalization for [`StreamingBlobSink`].
//!
//! Shares the exact `10 MiB` constant-memory pipeline, strict `10,485,760` B non-trailing
//! S3 parts, SHA-256 deduplication, and atomic storage reservation settlement with regular
//! file uploads while attaching directly to `dav_nodes` inside a single DB transaction.

use bytes::Bytes;
use fvoci_model::Sha256Digest;
use fvoci_model::dav::DavWriteGuard;
use fvoci_store::dav::{CommitDavShortHit, CommitDavUploaded, PutDavOutcome, PutEmptyDav};
use sha2::Digest as _;
use tokio::fs::File;
use tokio::io::AsyncWriteExt as _;

use super::finalize::abort_reason_for;
use super::{LocalTempStream, StreamingBlobSink};
use crate::app::App;
use crate::app::dav::{DavPutResult, DavWriteError};
use crate::app::loose_objects::{WRITING_GRACE_MILLIS, Written};
use crate::app::upload_limits::remove_local_file;
use crate::auth::now_millis;
use crate::error::AppError;
use crate::metrics::UploadAbortReason;

/// Target metadata for committing a streamed WebDAV `PUT` into `dav_nodes`.
#[derive(Debug, Clone, Copy)]
pub struct DavPutTarget<'a> {
    /// Parent collection UUID (`dav_nodes.id`).
    pub parent_id: &'a str,
    /// Canonical NFC filename (already validated by `DavSegment`).
    pub name: &'a str,
    /// Media type (`application/octet-stream` default).
    pub content_type: &'a str,
    /// Actor user UUID.
    pub actor_id: &'a str,
    /// Optional client modification time (ms since Unix epoch).
    pub mtime: Option<i64>,
    /// What the request's checks found, checked again with the tree held.
    pub guard: DavWriteGuard<'a>,
}

impl StreamingBlobSink {
    /// Finalizes a streamed WebDAV `PUT`, atomically deduplicating/inserting its `blobs`
    /// row, upserting the `dav_nodes` row, settling the storage reservation, and deleting
    /// any newly-zeroed or duplicate blob objects post-commit.
    ///
    /// # Errors
    ///
    /// Returns `404` if `target.parent_id` disappeared, `405`/`400` if target is a
    /// collection, `507` on quota exhaustion, or storage/DB errors; aborts cleanly on error.
    pub(crate) async fn finish_dav(
        mut self,
        target: DavPutTarget<'_>,
    ) -> Result<DavPutResult, DavWriteError> {
        let result = self.finish_dav_inner(target).await;
        if let Err(error) = result {
            let reason = match &error {
                DavWriteError::Failed(failed) => abort_reason_for(failed),
                DavWriteError::Refused(_) => UploadAbortReason::Error,
            };
            self.abort_internal(reason).await;
            return Err(error);
        }
        self.finished = true;
        result.map(DavPutResult::from)
    }

    async fn finish_dav_inner(
        &mut self,
        target: DavPutTarget<'_>,
    ) -> Result<PutDavOutcome, DavWriteError> {
        let res_id = self
            .reservation_id
            .clone()
            .ok_or_else(|| AppError::internal("blob sink already finalized"))?;
        let digest = Sha256Digest::from(<[u8; 32]>::from(self.hasher.clone().finalize()));
        let size = i64::try_from(self.total_written)
            .map_err(|_| AppError::internal("upload size overflow"))?;
        if self.multipart_id.is_none() && self.local_temp.is_none() {
            self.finish_dav_short(target, digest, size, &res_id).await
        } else if let Some(mp_id) = self.multipart_id.clone() {
            self.finish_dav_s3_multipart(target, mp_id, digest, size, &res_id)
                .await
        } else {
            self.finish_dav_local_long(target, digest, size, &res_id)
                .await
        }
    }

    async fn finish_dav_short(
        &mut self,
        target: DavPutTarget<'_>,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
    ) -> Result<PutDavOutcome, DavWriteError> {
        let cap = self.limits.max_storage_bytes;
        if size == 0 {
            let outcome = self
                .app
                .store()
                .put_dav_empty_resource(PutEmptyDav {
                    parent_id: target.parent_id,
                    name: target.name,
                    content_type: target.content_type,
                    actor_id: target.actor_id,
                    mtime: target.mtime,
                    reservation: Some((res_id, cap)),
                    complete_upload: None,
                    guard: target.guard,
                })
                .await?;
            self.reservation_id = None;
            self.buffer.clear();
            cleanup_dav_outcome(&self.app, &outcome).await;
            return Ok(outcome);
        }
        if let Some(outcome) = self
            .app
            .store()
            .commit_dav_short_blob_hit(CommitDavShortHit {
                parent_id: target.parent_id,
                name: target.name,
                content_type: target.content_type,
                actor_id: target.actor_id,
                mtime: target.mtime,
                sha256: digest,
                size,
                reservation_id: res_id,
                cap,
                complete_upload: None,
                guard: target.guard,
            })
            .await?
        {
            self.reservation_id = None;
            self.buffer.clear();
            cleanup_dav_outcome(&self.app, &outcome).await;
            return Ok(outcome);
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
        self.commit_dav_written(target, digest, size, res_id).await
    }

    async fn finish_dav_s3_multipart(
        &mut self,
        target: DavPutTarget<'_>,
        multipart_id: String,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
    ) -> Result<PutDavOutcome, DavWriteError> {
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
        self.commit_dav_written(target, digest, size, res_id).await
    }

    /// Commits the body spooled to the local temporary file, which is gone afterwards
    /// whatever the outcome: a commit that fails leaves no `.part` file behind.
    async fn finish_dav_local_long(
        &mut self,
        target: DavPutTarget<'_>,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
    ) -> Result<PutDavOutcome, DavWriteError> {
        let temp = self
            .local_temp
            .take()
            .ok_or_else(|| AppError::internal("missing local temp"))?;
        let path = temp.path.clone();
        let outcome = self
            .commit_dav_local_temp(temp, target, digest, size, res_id)
            .await;
        if outcome.is_err() {
            remove_local_file(&path).await;
        }
        outcome
    }

    async fn commit_dav_local_temp(
        &mut self,
        mut temp: LocalTempStream,
        target: DavPutTarget<'_>,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
    ) -> Result<PutDavOutcome, DavWriteError> {
        let cap = self.limits.max_storage_bytes;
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
        if let Some(outcome) = self
            .app
            .store()
            .commit_dav_short_blob_hit(CommitDavShortHit {
                parent_id: target.parent_id,
                name: target.name,
                content_type: target.content_type,
                actor_id: target.actor_id,
                mtime: target.mtime,
                sha256: digest,
                size,
                reservation_id: res_id,
                cap,
                complete_upload: None,
                guard: target.guard,
            })
            .await?
        {
            self.reservation_id = None;
            remove_local_file(&temp.path).await;
            cleanup_dav_outcome(&self.app, &outcome).await;
            return Ok(outcome);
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
        self.commit_dav_written(target, digest, size, res_id).await
    }

    async fn commit_dav_written(
        &mut self,
        target: DavPutTarget<'_>,
        digest: Sha256Digest,
        size: i64,
        res_id: &str,
    ) -> Result<PutDavOutcome, DavWriteError> {
        let outcome = match self
            .app
            .store()
            .commit_dav_uploaded_blob(CommitDavUploaded {
                parent_id: target.parent_id,
                name: target.name,
                content_type: target.content_type,
                actor_id: target.actor_id,
                mtime: target.mtime,
                new_blob_id: &self.blob_id,
                sha256: digest,
                size,
                reservation_id: res_id,
                cap: self.limits.max_storage_bytes,
                complete_upload: None,
                guard: target.guard,
            })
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
        cleanup_dav_outcome(&self.app, &outcome).await;
        Ok(outcome)
    }
}

/// Best-effort post-commit removal of duplicate or newly-unreferenced blob objects.
pub(crate) async fn cleanup_dav_outcome(app: &App, outcome: &PutDavOutcome) {
    if let Some(discard) = outcome.discard_path.as_deref()
        && !app.remove_doomed_now(discard).await
    {
        tracing::warn!(
            path = discard,
            "post-commit delete of duplicate DAV blob deferred to sweep"
        );
    }
    for path in &outcome.zeroed_blob_paths {
        if !app.remove_doomed_now(path).await {
            tracing::warn!(
                path,
                "post-commit delete of unreferenced DAV blob deferred to sweep"
            );
        }
    }
}
