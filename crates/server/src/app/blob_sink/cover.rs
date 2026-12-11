//! A cover image's upload, committed with the cover that names it.
//!
//! A cover is at most `COVER_MAX_BYTES` (5 MiB), under one part (`BLOB_PART_BYTES`), so it
//! is always held in the sink's buffer and written with one `PutObject` on a miss, never
//! in parts nor spooled; a sink that did either is refused.

use bytes::Bytes;
use fvoci_model::Sha256Digest;
use fvoci_model::appearance::{AppearanceTargetKind, CoverMime};
use fvoci_store::{AppearanceMutation, CommitCover, SettleReservation};
use sha2::Digest as _;

use super::StreamingBlobSink;
use super::finalize::abort_reason_for;
use crate::app::loose_objects::{WRITING_GRACE_MILLIS, Written};
use crate::auth::now_millis;
use crate::error::AppError;

/// The page or board a streamed cover image goes to, and the type its bytes showed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CoverPlace<'a> {
    /// Workspace of the target.
    pub(crate) workspace_id: &'a str,
    /// Whether the target is a board or a block.
    pub(crate) target_kind: AppearanceTargetKind,
    /// The board or block.
    pub(crate) target_id: &'a str,
    /// The raster type sniffed from the first bytes.
    pub(crate) mime: CoverMime,
}

impl StreamingBlobSink {
    /// Finalizes a cover image's upload: its blob, the cover of `place` that names it,
    /// the release of the cover it replaces and the storage reservation are committed in
    /// one transaction. Deleting the objects the outcome dooms is the caller's.
    ///
    /// # Errors
    ///
    /// Returns `404` if the target is gone, `507 storage_full`, or storage/database
    /// errors; the upload is aborted then and nothing is counted.
    pub(crate) async fn finish_cover(
        mut self,
        place: CoverPlace<'_>,
    ) -> Result<AppearanceMutation, AppError> {
        let result = self.finish_cover_inner(place).await;
        match &result {
            Ok(_) => self.finished = true,
            Err(error) => {
                let reason = abort_reason_for(error);
                self.abort_internal(reason).await;
            }
        }
        result
    }

    async fn finish_cover_inner(
        &mut self,
        place: CoverPlace<'_>,
    ) -> Result<AppearanceMutation, AppError> {
        if self.multipart_id.is_some() || self.local_temp.is_some() {
            return Err(AppError::internal(
                "a cover image outgrew the sink's buffer",
            ));
        }
        let res_id = self
            .reservation_id
            .clone()
            .ok_or_else(|| AppError::internal("blob sink already finalized"))?;
        let cover = CommitCover {
            workspace_id: place.workspace_id,
            target_kind: place.target_kind,
            target_id: place.target_id,
            mime: place.mime,
            sha256: Sha256Digest::from(<[u8; 32]>::from(self.hasher.clone().finalize())),
            size: i64::try_from(self.total_written)
                .map_err(|_| AppError::internal("upload size overflow"))?,
            reservation: SettleReservation {
                id: &res_id,
                cap: self.limits.max_storage_bytes,
            },
        };
        if let Some(outcome) = self.app.store().commit_cover_blob_hit(cover).await? {
            self.reservation_id = None;
            self.buffer.clear();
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
        match self
            .app
            .store()
            .commit_uploaded_cover(cover, &self.blob_id)
            .await
        {
            Ok(outcome) => {
                self.reservation_id = None;
                Ok(outcome)
            }
            Err(error) => {
                self.app
                    .give_up_writing(&self.blob_path, Written::of_store_error(&error))
                    .await;
                Err(error.into())
            }
        }
    }
}
