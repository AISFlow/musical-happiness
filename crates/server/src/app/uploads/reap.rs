//! Background sweep of expired TUS and signed uploads, expired storage reservations, residual
//! `< 10 MiB` staged tails, and orphaned S3 multipart uploads (`ListMultipartUploads`).

use super::CLOSED_UPLOAD_GRACE_MILLIS;
use crate::app::App;
use crate::error::AppError;
use crate::metrics::UploadAbortReason;

/// Minimum age before an unowned open S3 multipart upload is considered orphaned (24 h).
const ORPHAN_MULTIPART_MIN_AGE_MILLIS: i64 = 24 * 60 * 60 * 1000;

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
            match self.store().delete_upload(&upload.id).await {
                Ok(Some(deleted)) => {
                    // Completed file uploads stay closed only for HEAD recovery; reaping
                    // their grace row is not an abort.
                    if deleted.completed_file_id.is_empty() {
                        self.cleanup_upload_artifacts(&deleted, UploadAbortReason::Expired)
                            .await;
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

    async fn sweep_orphan_s3_multiparts(
        &self,
        s3: &crate::storage::S3Files,
        now: i64,
    ) -> Result<(usize, usize), AppError> {
        let open_in_bucket = s3.list_multipart_uploads().await?;
        if open_in_bucket.is_empty() {
            return Ok((0, 0));
        }
        // Query live upload rows AFTER listing S3 so a TUS upload created right after
        // `ListMultipartUploads` is never mistaken for an orphan.
        let owned = self.store().active_multipart_ids().await?;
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
                || owned.contains(&entry.upload_id)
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
}
