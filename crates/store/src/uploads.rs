//! Unified TUS v1.0.0 resumable upload sessions (`uploads`).
//!
//! Each session is org-walled via RLS and owned by the user who opened it. Concurrent
//! `PATCH` calls are serialized via `SELECT ... FOR UPDATE`, enforcing strict
//! `Upload-Offset` matching and persisting incremental `Sha256` state across requests.

use std::collections::HashSet;

use fvoci_model::{Upload, UploadPartEtag, UploadPurpose};

use crate::Store;
use crate::db::{FromRow, Id, LockRank, OptId, OptTime, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::files::check_new_path;
use crate::storage_quota;

const UPLOAD_COLUMNS: &str = "id, user_id, container_id, name, size, content_type, part_size, \
                              created_at, expires_at, closed_at, multipart_id, path, purpose, \
                              upload_offset, sha256_state, blob_id, reservation_id, part_etags, \
                              staged_tail_bytes, patching, patching_since";

/// What the open upload sessions hold back across the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UploadUsage {
    /// Open sessions for this user.
    pub user_sessions: i64,
    /// Declared bytes across this user's open sessions.
    pub user_bytes: i64,
    /// Declared bytes across all open sessions on the server.
    pub server_bytes: i64,
}

/// Server-wide open upload session counts for metrics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OpenUploads {
    /// Open upload sessions.
    pub sessions: i64,
    /// Declared bytes across open sessions.
    pub bytes: i64,
}

/// State persisted when a TUS `PATCH` request commits its bytes.
#[derive(Debug, Clone)]
pub struct TusPatchAdvance {
    /// New committed TUS byte offset (`Upload-Offset`).
    pub offset: i64,
    /// Updated serialized incremental `Sha256` state, or `None` when cleared.
    pub sha256_state: Option<Vec<u8>>,
    /// Active S3 multipart upload identifier (empty while single-part / not yet started).
    pub multipart_id: String,
    /// Complete list of flushed S3 multipart parts (`1..=N`).
    pub part_etags: Vec<UploadPartEtag>,
    /// Bytes held in the session's residual `< 10 MiB` staged tail file.
    pub staged_tail_bytes: i64,
    /// Optional closed timestamp (set when an import archive finishes receiving bytes).
    pub closed_at: Option<i64>,
}

/// Outcome of claiming an upload for `importArchive`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimedImportUpload {
    /// The upload is a completed archive ready for import; `closed_at` is now set.
    Ready(Box<Upload>),
    /// The upload belongs to a file, not an archive import.
    WrongPurpose,
    /// The archive has not received all declared bytes yet (`offset < size`).
    Incomplete {
        /// Bytes received so far.
        offset: i64,
        /// Total declared bytes.
        size: i64,
    },
}

/// Returns `Err` -> `Ok(None)` for invalid UUIDs.
fn ignore_invalid_id<T>(err: StoreError) -> Result<Option<T>, StoreError> {
    match err {
        StoreError::InvalidId(_) => Ok(None),
        other => Err(other),
    }
}

/// Fetches a locked `uploads` row for `(upload_id, user_id)`, ignoring malformed IDs.
async fn fetch_locked_user_upload(
    scope: &mut Scope<'_>,
    upload_id: &str,
    user_id: &str,
) -> Result<Option<Upload>, StoreError> {
    let mut sql = scope.sql(["SELECT ", UPLOAD_COLUMNS, " FROM uploads WHERE id = "]);
    sql.bind(Id(upload_id))
        .push_bind(" AND user_id = ", Id(user_id))
        .push_lock(scope.row_lock(LockRank::Upload, upload_id, RowLock::Update));
    let row = scope.fetch_optional(sql).await.or_else(ignore_invalid_id)?;
    row.as_ref().map(Upload::from_row).transpose()
}

impl Store {
    /// Creates a TUS session and, when `storage_cap` is `Some(cap)`, atomically reserves
    /// `upload.size` bytes against `org_storage` in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::StorageFull`], [`StoreError::InvalidId`],
    /// [`StoreError::InvalidPath`], or [`StoreError::Database`].
    pub async fn create_tus_upload(
        &self,
        upload: &Upload,
        storage_cap: Option<i64>,
    ) -> Result<Upload, StoreError> {
        check_new_path(&upload.path)?;
        self.transaction(async |scope| {
            let mut created = upload.clone();
            if let Some(cap) = storage_cap {
                let res = storage_quota::reserve_in_tx(scope, upload.size, cap, upload.expires_at)
                    .await?;
                created.reservation_id = Some(res.id);
            }
            insert_upload(scope, &created).await?;
            Ok(created)
        })
        .await
    }

    /// Returns the user's non-expired upload session `upload_id` at `now`.
    ///
    /// # Errors
    /// Returns [`StoreError::NotFound`] if missing, another user's, or expired.
    pub async fn get_upload(
        &self,
        upload_id: &str,
        user_id: &str,
        now: i64,
    ) -> Result<Upload, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", UPLOAD_COLUMNS, " FROM uploads WHERE id = "]);
            sql.bind(Id(upload_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(" AND expires_at > ", Time(now));
            let row = scope.fetch_optional(sql).await.or_else(ignore_invalid_id)?;
            row.as_ref()
                .map(Upload::from_row)
                .transpose()?
                .ok_or_else(|| StoreError::not_found("upload"))
        })
        .await
    }

    /// Locks the TUS session with `SELECT ... FOR UPDATE`, verifies ownership, liveness,
    /// non-concurrency, and `Upload-Offset == expected_offset`, and marks `patching = true`.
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
            let Some(upload) = fetch_locked_user_upload(scope, upload_id, user_id).await? else {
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
            let mut upd = scope.sql("UPDATE uploads SET patching = ");
            upd.bind(true)
                .push_bind(", patching_since = ", Time(now))
                .push_bind(" WHERE id = ", Id(upload_id));
            scope.execute(upd).await?;
            Ok(upload)
        })
        .await
    }

    /// Commits a TUS `PATCH` step under `SELECT ... FOR UPDATE`, advancing `upload_offset`,
    /// saving incremental `sha256_state`, `multipart_id`, `part_etags`, and
    /// `staged_tail_bytes`, and releasing the `patching` lease.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UploadOffsetConflict`], [`StoreError::NotFound`], or
    /// [`StoreError::Database`].
    pub async fn advance_tus_patch(
        &self,
        upload_id: &str,
        expected_offset: i64,
        advance: &TusPatchAdvance,
    ) -> Result<(), StoreError> {
        let etags_json =
            serde_json::to_string(&advance.part_etags).map_err(|error| StoreError::Corrupt {
                column: "part_etags",
                reason: error.to_string(),
            })?;
        self.transaction(async |scope| {
            let mut lock = scope.sql("SELECT upload_offset FROM uploads WHERE id = ");
            lock.bind(Id(upload_id)).push_lock(scope.row_lock(
                LockRank::Upload,
                upload_id,
                RowLock::Update,
            ));
            let Some(current): Option<i64> = scope.first(lock).await? else {
                return Err(StoreError::not_found("upload"));
            };
            if current != expected_offset {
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
                .push_bind(", closed_at = ", OptTime(advance.closed_at))
                .push_bind(", patching = ", false)
                .push(", patching_since = NULL WHERE id = ")
                .bind(Id(upload_id));
            scope.execute(upd).await?;
            Ok(())
        })
        .await
    }

    /// Releases the `patching` lease on `upload_id` without advancing `upload_offset`.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn release_tus_patch(&self, upload_id: &str) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            let mut upd = scope.sql("UPDATE uploads SET patching = ");
            upd.bind(false)
                .push(", patching_since = NULL WHERE id = ")
                .bind(Id(upload_id));
            scope.execute(upd).await?;
            Ok(())
        })
        .await
    }

    /// Atomically terminates the user's upload session (`DELETE`) and releases its reservation.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn terminate_tus_upload(
        &self,
        upload_id: &str,
        user_id: &str,
    ) -> Result<Option<Upload>, StoreError> {
        self.transaction(async |scope| {
            let Some(upload) = fetch_locked_user_upload(scope, upload_id, user_id).await? else {
                return Ok(None);
            };
            let mut del = scope.sql("DELETE FROM uploads WHERE id = ");
            del.bind(Id(upload_id));
            scope.execute(del).await?;
            if let Some(res_id) = &upload.reservation_id {
                storage_quota::release_in_tx(scope, res_id, None).await?;
            }
            Ok(Some(upload))
        })
        .await
    }

    /// Claims a finished archive upload for `importArchive` under `SELECT ... FOR UPDATE`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if missing, expired, or already claimed.
    pub async fn claim_import_upload(
        &self,
        upload_id: &str,
        user_id: &str,
        workspace_id: &str,
        now: i64,
    ) -> Result<ClaimedImportUpload, StoreError> {
        self.transaction(async |scope| {
            let Some(upload) = fetch_locked_user_upload(scope, upload_id, user_id).await? else {
                return Err(StoreError::not_found("upload"));
            };
            if upload.expires_at <= now || upload.closed_at.is_some() {
                return Err(StoreError::not_found("upload"));
            }
            if upload.purpose != UploadPurpose::Import {
                return Ok(ClaimedImportUpload::WrongPurpose);
            }
            if upload.workspace_id != workspace_id {
                return Err(StoreError::not_found("upload"));
            }
            if upload.offset < upload.size {
                return Ok(ClaimedImportUpload::Incomplete {
                    offset: upload.offset,
                    size: upload.size,
                });
            }
            let mut upd = scope.sql("UPDATE uploads SET closed_at = ");
            upd.bind(Time(now)).push_bind(" WHERE id = ", Id(upload_id));
            scope.execute(upd).await?;
            Ok(ClaimedImportUpload::Ready(Box::new(upload)))
        })
        .await
    }

    /// Returns expired or stale closed upload sessions for the background reaper.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn uploads_to_clean_up(
        &self,
        now: i64,
        closed_before: i64,
    ) -> Result<Vec<Upload>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                UPLOAD_COLUMNS,
                " FROM uploads WHERE (closed_at IS NULL AND expires_at <= ",
            ]);
            sql.bind(Time(now))
                .push_bind(") OR (closed_at < ", Time(closed_before))
                .push(") ORDER BY expires_at");
            scope.all(sql).await
        })
        .await
    }

    /// Atomically deletes an upload session and releases its storage reservation.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn delete_upload(&self, upload_id: &str) -> Result<Option<Upload>, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                UPLOAD_COLUMNS,
                ", org_id FROM uploads WHERE id = ",
            ]);
            sql.bind(Id(upload_id)).push_lock(scope.row_lock(
                LockRank::Upload,
                upload_id,
                RowLock::Update,
            ));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let (upload, org_id) = (Upload::from_row(&row)?, row.id(21)?);
            let mut del = scope.sql("DELETE FROM uploads WHERE id = ");
            del.bind(Id(upload_id));
            scope.execute(del).await?;
            if let Some(res_id) = &upload.reservation_id {
                storage_quota::release_in_tx(scope, res_id, Some(&org_id)).await?;
            }
            Ok(Some(upload))
        })
        .await
    }

    /// Returns the identifiers of all upload rows visible to this handle.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn upload_ids(&self) -> Result<Vec<String>, StoreError> {
        self.with_conn(async |scope| scope.all(scope.sql("SELECT id FROM uploads")).await)
            .await
    }

    /// Returns all active S3 `multipart_id`s owned by live `uploads` rows across all orgs.
    /// # Errors
    /// Returns [`StoreError::Database`] on query failure.
    #[expect(
        clippy::disallowed_methods,
        reason = "reconciles live S3 multipart uploads across all organizations"
    )]
    pub async fn active_multipart_ids(&self) -> Result<HashSet<String>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let ids: Vec<String> = scope
                    .all(scope.sql("SELECT multipart_id FROM uploads WHERE multipart_id <> ''"))
                    .await?;
                Ok(ids.into_iter().collect())
            })
            .await
    }
}

async fn insert_upload(scope: &mut Scope<'_>, upload: &Upload) -> Result<(), StoreError> {
    let target = match upload.purpose {
        UploadPurpose::File => &upload.container_id,
        UploadPurpose::Import => &upload.workspace_id,
    };
    let etags_json =
        serde_json::to_string(&upload.part_etags).map_err(|error| StoreError::Corrupt {
            column: "part_etags",
            reason: error.to_string(),
        })?;
    let mut sql = scope.sql(["INSERT INTO uploads (", UPLOAD_COLUMNS, ") VALUES ("]);
    sql.bind(Id(&upload.id))
        .push_bind(", ", Id(&upload.user_id))
        .push_bind(", ", Id(target))
        .push_bind(", ", &upload.name)
        .push_bind(", ", upload.size)
        .push_bind(", ", &upload.content_type)
        .push_bind(", ", upload.part_size)
        .push_bind(", ", Time(upload.created_at))
        .push_bind(", ", Time(upload.expires_at))
        .push_bind(", ", OptTime(upload.closed_at))
        .push_bind(", ", &upload.multipart_id)
        .push_bind(", ", &upload.path)
        .push_bind(", ", upload.purpose.as_str())
        .push_bind(", ", upload.offset);
    match &upload.sha256_state {
        Some(state) => sql.push_bind(", ", Param::Bytes(state.clone())),
        None => sql.push(", NULL"),
    };
    sql.push_bind(", ", OptId(upload.blob_id.as_deref().unwrap_or_default()))
        .push_bind(
            ", ",
            OptId(upload.reservation_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", ", Param::Jsonb(etags_json))
        .push_bind(", ", upload.staged_tail_bytes)
        .push_bind(", ", upload.patching)
        .push_bind(", ", OptTime(upload.patching_since))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

impl FromRow for Upload {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let target = row.id(2)?;
        let purpose_name = row.text(12)?;
        let purpose =
            UploadPurpose::from_name(&purpose_name).ok_or_else(|| StoreError::Corrupt {
                column: "purpose",
                reason: format!("unknown upload purpose {purpose_name:?}"),
            })?;
        let (container_id, workspace_id) = match purpose {
            UploadPurpose::File => (target, String::new()),
            UploadPurpose::Import => (String::new(), target),
        };
        let raw_sha = row.bytes(14)?;
        let part_etags: Vec<UploadPartEtag> = serde_json::from_value(row.json(17, "part_etags")?)
            .map_err(|error| StoreError::Corrupt {
            column: "part_etags",
            reason: error.to_string(),
        })?;
        Ok(Self {
            id: row.id(0)?,
            user_id: row.id(1)?,
            purpose,
            container_id,
            workspace_id,
            name: row.text(3)?,
            size: row.int(4)?,
            content_type: row.text(5)?,
            part_size: row.int(6)?,
            created_at: row.time(7)?,
            expires_at: row.time(8)?,
            closed_at: row.opt_time(9)?,
            multipart_id: row.text(10)?,
            path: row.text(11)?,
            offset: row.int(13)?,
            sha256_state: (!raw_sha.is_empty()).then_some(raw_sha),
            blob_id: row.opt_id(15)?,
            reservation_id: row.opt_id(16)?,
            part_etags,
            staged_tail_bytes: row.int(18)?,
            patching: row.bool(19)?,
            patching_since: row.opt_time(20)?,
        })
    }
}
