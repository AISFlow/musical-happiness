//! Background sweep of expired TUS and signed uploads, expired storage reservations, residual
//! `< 10 MiB` staged tails, and orphaned S3 multipart uploads (`ListMultipartUploads`).

use fvoci_model::{SignedUpload, Upload};

use super::CLOSED_UPLOAD_GRACE_MILLIS;
use super::signed::STALE_COMMIT_MILLIS;
use crate::app::App;
use crate::app::loose_objects::Written;
use crate::app::upload_limits::remove_files_with_prefix;
use crate::error::AppError;
use crate::metrics::UploadAbortReason;

/// Minimum age before an unowned open S3 multipart upload is considered orphaned (24 h):
/// longer than any upload in parts is written, the hour and a quarter of a signed
/// upload and the two hours of a single request's among them.
const ORPHAN_MULTIPART_MIN_AGE_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// The most signed uploads the sweep reads at once.
const SIGNED_SWEEP_BATCH: i64 = 100;

/// The most batches one sweep takes: one that came back full is followed by the next
/// at once, and what is left after these waits for the next sweep.
const SIGNED_SWEEP_BATCHES: usize = 10;

/// How far the sweep moves a row it failed on.
const SIGNED_SWEEP_RETRY_MILLIS: i64 = 15 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TusSpoolScope {
    VerifyOnly,
    VerifyAndTails,
}

/// Summary of one upload and orphan-multipart cleanup sweep.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanedUp {
    /// Expired or closed upload sessions removed.
    pub removed: usize,
    /// Expired standalone storage reservations reaped.
    pub reservations_reaped: u64,
    /// Orphan S3 multipart uploads aborted via `ListMultipartUploads`.
    pub orphan_multiparts_aborted: usize,
    /// Sessions or multiparts that failed cleanup and remain for the next pass.
    pub left: usize,
}

impl App {
    /// Sweeps expired TUS uploads (past `Upload-Expires`), expired storage reservations,
    /// residual `< 10 MiB` staged tails, and stale open S3 multipart uploads under fvoci's
    /// prefix not owned by any live upload row, active `StreamingBlobSink`, or active
    /// `S3Files::write` (`BufWriter`).
    ///
    /// # Errors
    ///
    /// Returns `503` if this server does not hold the server lock, or database errors.
    pub async fn clean_up_uploads(&self, now: i64) -> Result<CleanedUp, AppError> {
        self.require_server_lock()?;
        let closed_before = now.saturating_sub(CLOSED_UPLOAD_GRACE_MILLIS);
        let expired = self.store().uploads_to_clean_up(now, closed_before).await?;
        let mut summary = CleanedUp::default();

        for upload in expired {
            if !self.sweep_upload_spools_before_reap(&upload).await {
                summary.left += 1;
                continue;
            }
            match self.store().delete_upload(&upload.id).await {
                Ok(Some(deleted)) => {
                    // Completed file uploads stay closed only for HEAD recovery; reaping
                    // their grace row is not an abort.
                    if deleted.completed_file_id.is_empty() {
                        self.cleanup_upload_artifacts(&deleted, UploadAbortReason::Expired)
                            .await;
                    } else if upload.completed_file_id.is_empty() {
                        self.sweep_verify_spools_best_effort(&deleted.id).await;
                    }
                    summary.removed += 1;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, upload_id = upload.id, "failed to delete expired upload");
                    summary.left += 1;
                }
            }
        }

        let (swept, left) = self.sweep_signed_uploads(now).await;
        summary.removed += swept;
        summary.left += left;

        match self.store().reap_expired_reservations(now).await {
            Ok(reaped) => {
                if reaped.count > 0 {
                    tracing::info!(
                        count = reaped.count,
                        bytes = reaped.bytes,
                        "reaped expired storage reservations"
                    );
                }
                summary.reservations_reaped = reaped.count;
            }
            Err(error) => {
                tracing::warn!(%error, "failed to reap expired storage reservations");
                summary.left += 1;
            }
        }

        match self.store().prune_expired_dav_locks(now).await {
            Ok(pruned) if pruned > 0 => {
                tracing::info!(pruned, "pruned expired WebDAV locks");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to prune expired WebDAV locks");
                summary.left += 1;
            }
        }

        if let Some(s3) = self.files().multipart() {
            match self.sweep_orphan_s3_multiparts(s3, now).await {
                Ok((aborted, failed)) => {
                    if aborted > 0 {
                        tracing::info!(orphans = aborted, "swept orphaned S3 multipart uploads");
                    }
                    summary.orphan_multiparts_aborted = aborted;
                    summary.left += failed;
                }
                Err(error) => {
                    tracing::warn!(%error, "failed to list open S3 multipart uploads");
                    summary.left += 1;
                }
            }
        }

        Ok(summary)
    }

    /// Best-effort post-deletion sweep of `tus-verify` and `tus-tails` spools after an
    /// upload has been aborted or its expired row deleted; warnings are already logged on
    /// incomplete sweeps.
    pub(super) async fn sweep_aborted_tus_spools(&self, upload_id: &str) {
        let _all_removed = self
            .sweep_tus_spools(upload_id, TusSpoolScope::VerifyAndTails)
            .await;
    }

    async fn sweep_verify_spools_best_effort(&self, upload_id: &str) {
        let _all_removed = self
            .sweep_tus_spools(upload_id, TusSpoolScope::VerifyOnly)
            .await;
    }

    async fn sweep_upload_spools_before_reap(&self, upload: &Upload) -> bool {
        let scope = if upload.completed_file_id.is_empty() {
            TusSpoolScope::VerifyAndTails
        } else {
            TusSpoolScope::VerifyOnly
        };
        self.sweep_tus_spools(&upload.id, scope).await
    }

    async fn sweep_tus_spools(&self, upload_id: &str, scope: TusSpoolScope) -> bool {
        let prefix = format!("{upload_id}.");
        let tmp = self.config().tmp_dir();
        let verify_ok = remove_files_with_prefix(&tmp.join("tus-verify"), &prefix).await;
        let tails_ok = match scope {
            TusSpoolScope::VerifyAndTails => {
                remove_files_with_prefix(&tmp.join("tus-tails"), &prefix).await
            }
            TusSpoolScope::VerifyOnly => true,
        };
        if !(verify_ok && tails_ok) {
            tracing::warn!(
                upload_id,
                ?scope,
                verify_ok,
                tails_ok,
                "TUS staging spool sweep incomplete"
            );
            return false;
        }
        true
    }

    async fn sweep_orphan_s3_multiparts(
        &self,
        s3: &crate::storage::S3Files,
        now: i64,
    ) -> Result<(usize, usize), AppError> {
        let open_in_bucket = s3.list_multipart_uploads().await?;
        if open_in_bucket.is_empty() {
            return Ok((0, 0));
        }
        // Query live upload rows AFTER listing S3 so an upload created right after
        // `ListMultipartUploads` is never mistaken for an orphan. A row owns what is
        // listed at its key: R2 lists an upload under another identifier than the one it
        // gave, a new one each time, so no identifier listed is one a row holds. The
        // identifier listed is what ends the upload (`AbortMultipartUpload` takes it).
        // For the same reason the identifiers of the sinks at work match only on a store
        // that lists what it gave: on R2 a sink is kept by its age, as no request that
        // writes one lasts the day an orphan must be old.
        let owned = self.store().open_upload_paths().await?;
        let min_age = self
            .config()
            .uploads
            .expiration_millis()
            .max(ORPHAN_MULTIPART_MIN_AGE_MILLIS);
        let orphan_before = now.saturating_sub(min_age);
        let mut aborted = 0usize;
        let mut failed = 0usize;
        for entry in open_in_bucket {
            let old_enough = entry
                .initiated_at
                .is_some_and(|initiated| initiated <= orphan_before);
            if !old_enough
                || owned.contains(&entry.path)
                || self
                    .upload_concurrency()
                    .is_sink_multipart_active(&entry.upload_id)
                || s3.is_write_active(&entry.path)
            {
                continue;
            }
            match s3.abort_multipart(&entry.path, &entry.upload_id).await {
                Ok(()) => {
                    self.metrics()
                        .upload_aborted(UploadAbortReason::OrphanMultipart);
                    tracing::info!(
                        path = entry.path,
                        multipart_id = entry.upload_id,
                        "aborted orphaned S3 multipart upload"
                    );
                    aborted += 1;
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        path = entry.path,
                        multipart_id = entry.upload_id,
                        "failed to abort orphaned S3 multipart upload"
                    );
                    failed += 1;
                }
            }
        }
        Ok((aborted, failed))
    }
    /// Sweeps the signed uploads whose time came at `now`, [`SIGNED_SWEEP_BATCH`] at
    /// once and at most [`SIGNED_SWEEP_BATCHES`] batches: an open one is given up, its
    /// parts aborted by the identifier its row holds and its object removed; a closed
    /// one is forgotten. A row the sweep fails on is moved behind the others. Returns
    /// how many were swept and how many were left.
    async fn sweep_signed_uploads(&self, now: i64) -> (usize, usize) {
        let stale_before = now.saturating_sub(STALE_COMMIT_MILLIS);
        let (mut swept, mut left) = (0, 0);
        for _ in 0..SIGNED_SWEEP_BATCHES {
            let due = match self
                .store()
                .signed_uploads_to_sweep((now, stale_before), SIGNED_SWEEP_BATCH)
                .await
            {
                Ok(due) => due,
                Err(error) => {
                    tracing::warn!(%error, "the signed uploads to sweep could not be read");
                    return (swept, left + 1);
                }
            };
            let full = i64::try_from(due.len()).unwrap_or(i64::MAX) >= SIGNED_SWEEP_BATCH;
            for upload in due {
                match self
                    .store()
                    .delete_signed_upload(&upload.id, (now, stale_before))
                    .await
                {
                    Ok(Some(deleted)) => {
                        if !deleted.path.is_empty() {
                            self.forget_uncommitted(&deleted).await;
                        }
                        swept += 1;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(%error, upload_id = upload.id, "a signed upload could not be swept");
                        left += 1;
                        let later = now.saturating_add(SIGNED_SWEEP_RETRY_MILLIS);
                        if let Err(error) = self.store().defer_signed_sweep(&upload.id, later).await
                        {
                            tracing::warn!(%error, upload_id = upload.id, "a signed upload the sweep failed on could not be moved on");
                        }
                    }
                }
            }
            if !full {
                break;
            }
        }
        (swept, left)
    }

    /// Removes what an upload nobody committed left in the bucket, its row gone. A `PUT`
    /// that began while its URL was good may still land, so the object goes an hour on,
    /// as that of a refused upload does. Parts that cannot be aborted are ended by the
    /// sweep of orphan uploads, or by the bucket's own rule.
    async fn forget_uncommitted(&self, upload: &SignedUpload) {
        if !upload.multipart_id.is_empty()
            && let Some(bucket) = self.files().multipart()
            && let Err(error) = bucket
                .abort_multipart(&upload.path, &upload.multipart_id)
                .await
        {
            tracing::warn!(%error, upload_id = upload.id, "the parts of a swept signed upload could not be aborted");
        }
        self.give_up_writing(&upload.path, Written::Unsettled).await;
    }
}
