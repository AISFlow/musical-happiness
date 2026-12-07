//! Fenced TUS `PATCH` lease lifecycle (`begin`, `refresh`, `advance`, `release`, and
//! atomic completion verification inside blob commit transactions).

use fvoci_model::{Sha256Digest, Upload, UploadPartEtag, new_id};

use super::fetch_locked_user_upload;
use crate::Store;
use crate::blobs::CompleteTusUpload;
use crate::db::{Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// State persisted when a TUS `PATCH` request commits its bytes.
#[derive(Debug, Clone)]
pub struct TusPatchAdvance {
    /// New committed TUS byte offset (`Upload-Offset`).
    pub offset: i64,
    /// Serialized `Sha256` core state at the last flushed part boundary (or full offset for
    /// imports), or `None` when cleared.
    pub sha256_state: Option<Vec<u8>>,
    /// Active S3 multipart upload identifier (empty while single-part / not yet started).
    pub multipart_id: String,
    /// Complete list of flushed S3 multipart parts (`1..=N`).
    pub part_etags: Vec<UploadPartEtag>,
    /// Bytes held in the session's residual `< 10 MiB` staged tail file.
    pub staged_tail_bytes: i64,
    /// Lease token identifying the committed `tus-tails/{id}.{tail_lease}.tail` file.
    pub tail_lease: Option<String>,
    /// SHA-256 digest of the committed residual tail bytes, when `staged_tail_bytes > 0`.
    pub tail_sha256: Option<Sha256Digest>,
    /// Optional closed timestamp (set when an upload finishes).
    pub closed_at: Option<i64>,
}

/// Locks `uploads` at [`LockRank::Upload`] and verifies that `complete.patch_lease` still
/// owns the open upload at `complete.expected_offset` before committing blob/file rows.
pub(crate) async fn lock_and_verify_tus_lease_in_tx(
    scope: &mut Scope<'_>,
    complete: CompleteTusUpload<'_>,
) -> Result<(), StoreError> {
    let mut lock = scope
        .sql("SELECT upload_offset, patch_lease, closed_at IS NOT NULL FROM uploads WHERE id = ");
    lock.bind(Id(complete.upload_id)).push_lock(scope.row_lock(
        LockRank::Upload,
        complete.upload_id,
        RowLock::Update,
    ));
    let Some(row) = scope.fetch_optional(lock).await? else {
        return Err(StoreError::not_found("upload"));
    };
    let current_offset = row.int(0)?;
    let current_lease = row.opt_id(1)?;
    let closed = row.bool(2)?;
    if closed
        || current_lease.as_deref() != Some(complete.patch_lease)
        || current_offset != complete.expected_offset
    {
        return Err(StoreError::UploadOffsetConflict {
            expected: current_offset,
            actual: complete.expected_offset,
        });
    }
    Ok(())
}

/// Marks a verified TUS file upload as completed inside the same transaction that commits
/// its blob and `files` row, keeping `completed_file_id` available for `HEAD` recovery.
pub(crate) async fn mark_tus_upload_completed_in_tx(
    scope: &mut Scope<'_>,
    complete: CompleteTusUpload<'_>,
    stored_name: &str,
) -> Result<(), StoreError> {
    let mut upd = scope.sql("UPDATE uploads SET upload_offset = size, closed_at = ");
    upd.bind(Time(complete.completed_at))
        .push_bind(", patching = ", false)
        .push(", patching_since = NULL, patch_lease = NULL, tail_lease = NULL, ")
        .push("tail_sha256 = NULL, reservation_id = NULL, blob_id = NULL, path = '', ")
        .push("staged_tail_bytes = 0, multipart_id = '', sha256_state = NULL, ")
        .push("part_etags = '[]'::jsonb, completed_file_id = ")
        .bind(stored_name)
        .push_bind(" WHERE id = ", Id(complete.upload_id))
        .push_bind(" AND patch_lease = ", Id(complete.patch_lease));
    let rows = scope.execute(upd).await?;
    if rows != 1 {
        return Err(StoreError::UploadOffsetConflict {
            expected: complete.expected_offset,
            actual: complete.expected_offset,
        });
    }
    Ok(())
}

impl Store {
    /// Locks the TUS session with `SELECT ... FOR UPDATE`, verifies ownership, liveness,
    /// non-concurrency, and `Upload-Offset == expected_offset`, installs a fresh fencing
    /// `patch_lease` token, and returns the session with `patch_lease = Some(lease)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::UploadBusy`],
    /// [`StoreError::UploadOffsetConflict`], or [`StoreError::Database`].
    pub async fn begin_tus_patch(
        &self,
        upload_id: &str,
        user_id: &str,
        expected_offset: i64,
        now: i64,
        stale_patch_before: i64,
    ) -> Result<Upload, StoreError> {
        self.transaction(async |scope| {
            let Some(mut upload) = fetch_locked_user_upload(scope, upload_id, user_id).await?
            else {
                return Err(StoreError::not_found("upload"));
            };
            if upload.closed_at.is_some() || upload.expires_at <= now {
                return Err(StoreError::not_found("upload"));
            }
            let active = upload.patching
                && upload
                    .patching_since
                    .is_none_or(|since| since > stale_patch_before);
            if active {
                return Err(StoreError::UploadBusy);
            }
            if upload.offset != expected_offset {
                return Err(StoreError::UploadOffsetConflict {
                    expected: upload.offset,
                    actual: expected_offset,
                });
            }
            let lease = new_id();
            let mut upd = scope.sql("UPDATE uploads SET patching = ");
            upd.bind(true)
                .push_bind(", patching_since = ", Time(now))
                .push_bind(", patch_lease = ", Id(&lease))
                .push_bind(" WHERE id = ", Id(upload_id));
            scope.execute(upd).await?;
            upload.patching = true;
            upload.patching_since = Some(now);
            upload.patch_lease = Some(lease);
            Ok(upload)
        })
        .await
    }

    /// Refreshes `patching_since` for an active `PATCH` lease so healthy long-running
    /// streams never expire. Returns `false` if another `PATCH` has fenced/taken the lease.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn refresh_tus_patch_lease(
        &self,
        upload_id: &str,
        patch_lease: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut upd = scope.sql("UPDATE uploads SET patching_since = ");
            upd.bind(Time(now))
                .push_bind(" WHERE id = ", Id(upload_id))
                .push_bind(" AND patch_lease = ", Id(patch_lease))
                .push(" AND closed_at IS NULL");
            Ok(scope.execute(upd).await? == 1)
        })
        .await
    }

    /// Commits a TUS `PATCH` step under `SELECT ... FOR UPDATE`, fencing on `expected_lease`
    /// and `expected_offset` before advancing `upload_offset`, saving part-boundary
    /// `sha256_state`, `tail_lease`, `tail_sha256`, `multipart_id`, `part_etags`, and
    /// `staged_tail_bytes`, and releasing the `patching` lease.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UploadOffsetConflict`], [`StoreError::NotFound`], or
    /// [`StoreError::Database`].
    pub async fn advance_tus_patch(
        &self,
        upload_id: &str,
        expected_lease: &str,
        expected_offset: i64,
        advance: &TusPatchAdvance,
    ) -> Result<(), StoreError> {
        let etags_json =
            serde_json::to_string(&advance.part_etags).map_err(|error| StoreError::Corrupt {
                column: "part_etags",
                reason: error.to_string(),
            })?;
        self.transaction(async |scope| {
            let mut lock = scope.sql(
                "SELECT upload_offset, patch_lease, closed_at IS NOT NULL FROM uploads WHERE id = ",
            );
            lock.bind(Id(upload_id)).push_lock(scope.row_lock(
                LockRank::Upload,
                upload_id,
                RowLock::Update,
            ));
            let Some(row) = scope.fetch_optional(lock).await? else {
                return Err(StoreError::not_found("upload"));
            };
            let current = row.int(0)?;
            let current_lease = row.opt_id(1)?;
            let closed = row.bool(2)?;
            if closed
                || current_lease.as_deref() != Some(expected_lease)
                || current != expected_offset
            {
                return Err(StoreError::UploadOffsetConflict {
                    expected: current,
                    actual: expected_offset,
                });
            }
            let mut upd = scope.sql("UPDATE uploads SET upload_offset = ");
            upd.bind(advance.offset);
            match &advance.sha256_state {
                Some(state) => upd.push_bind(", sha256_state = ", Param::Bytes(state.clone())),
                None => upd.push(", sha256_state = NULL"),
            };
            upd.push_bind(", multipart_id = ", &advance.multipart_id)
                .push_bind(", part_etags = ", Param::Jsonb(etags_json))
                .push_bind(", staged_tail_bytes = ", advance.staged_tail_bytes)
                .push_bind(
                    ", tail_lease = ",
                    OptId(advance.tail_lease.as_deref().unwrap_or_default()),
                );
            match &advance.tail_sha256 {
                Some(digest) => {
                    upd.push_bind(", tail_sha256 = ", Param::Bytes(digest.as_slice().to_vec()))
                }
                None => upd.push(", tail_sha256 = NULL"),
            };
            upd.push_bind(", closed_at = ", OptTime(advance.closed_at))
                .push_bind(", patching = ", false)
                .push(", patching_since = NULL, patch_lease = NULL WHERE id = ")
                .bind(Id(upload_id))
                .push_bind(" AND patch_lease = ", Id(expected_lease));
            scope.execute(upd).await?;
            Ok(())
        })
        .await
    }

    /// Releases the `patching` lease on `upload_id` only if `patch_lease` still owns it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn release_tus_patch(
        &self,
        upload_id: &str,
        patch_lease: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let mut upd = scope.sql("UPDATE uploads SET patching = ");
            upd.bind(false)
                .push(", patching_since = NULL, patch_lease = NULL WHERE id = ")
                .bind(Id(upload_id))
                .push_bind(" AND patch_lease = ", Id(patch_lease));
            scope.execute(upd).await?;
            Ok(())
        })
        .await
    }
}
