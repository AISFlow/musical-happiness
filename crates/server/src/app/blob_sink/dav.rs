//! Atomic WebDAV `PUT` finalization for [`StreamingBlobSink`].
//!
//! Shares the exact `10 MiB` constant-memory pipeline, strict `10,485,760` B non-trailing
//! S3 parts, SHA-256 deduplication, and atomic storage reservation settlement with regular
//! file uploads while attaching directly to `dav_nodes` inside a single DB transaction.

use fvoci_model::Sha256Digest;
use fvoci_model::dav::DavWriteGuard;
use fvoci_store::dav::{CommitDavShortHit, CommitDavUploaded, PutDavOutcome, PutEmptyDav};
use sha2::Digest as _;

use super::StreamingBlobSink;
use super::finalize::{Held, abort_reason_for, recorded_or_given_up};
use crate::app::App;
use crate::app::dav::{DavPutResult, DavWriteError};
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
        let cap = self.limits.max_storage_bytes;
        let held = self.hold_all().await?;
        let hit = CommitDavShortHit {
            parent_id: target.parent_id,
            name: target.name,
            content_type: target.content_type,
            actor_id: target.actor_id,
            mtime: target.mtime,
            sha256: digest,
            size,
            reservation_id: &res_id,
            cap,
            complete_upload: None,
            guard: target.guard,
        };
        let store = self.app.store();
        let found = match held {
            Held::Buffered if size == 0 => {
                let empty = PutEmptyDav {
                    parent_id: target.parent_id,
                    name: target.name,
                    content_type: target.content_type,
                    actor_id: target.actor_id,
                    mtime: target.mtime,
                    reservation: Some((&res_id, cap)),
                    complete_upload: None,
                    guard: target.guard,
                };
                Some(store.put_dav_empty_resource(empty).await?)
            }
            Held::Buffered | Held::Spooled => store.commit_dav_short_blob_hit(hit).await?,
            Held::Parts => None,
        };
        let outcome = if let Some(outcome) = found {
            self.forget_held().await;
            outcome
        } else {
            self.write_held(held).await?;
            let recorded = (self.app.store())
                .commit_dav_uploaded_blob(dav_uploaded(hit, &self.blob_id))
                .await;
            let outcome = recorded_or_given_up(&self.app, &self.blob_path, recorded).await?;
            self.reservation_id = None;
            outcome
        };
        cleanup_dav_outcome(&self.app, &outcome).await;
        Ok(outcome)
    }
}

/// The commit of the bytes `hit` looked for, written to the blob `new_blob_id` after none
/// was found.
pub(crate) const fn dav_uploaded<'a>(
    hit: CommitDavShortHit<'a>,
    new_blob_id: &'a str,
) -> CommitDavUploaded<'a> {
    CommitDavUploaded {
        parent_id: hit.parent_id,
        name: hit.name,
        content_type: hit.content_type,
        actor_id: hit.actor_id,
        mtime: hit.mtime,
        new_blob_id,
        sha256: hit.sha256,
        size: hit.size,
        reservation_id: hit.reservation_id,
        cap: hit.cap,
        complete_upload: hit.complete_upload,
        guard: hit.guard,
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
