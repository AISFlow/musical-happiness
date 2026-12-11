//! Uploads a browser sends to the bucket itself (`signed_uploads`): the row the server
//! signs URLs for, the commit that holds it while it reads the object, and the sweep.
//!
//! A row is open until a commit makes it a file, in the transaction that records the
//! blob and the file ([`crate::BlobAttach::SignedFile`]), or gives it up. One commit
//! holds it at a time (`commit_lease`); no URL is signed for it while one does.

use fvoci_model::SignedUpload;

use super::ignore_invalid_id;
use crate::Store;
use crate::container_kinds::kind_from_text;
use crate::db::{FromRow, Id, LockRank, OptId, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::files::check_new_path;
use crate::storage_quota;

pub(super) const SIGNED_COLUMNS: &str = "id, user_id, container_id, name, size, content_type, \
                                         blob_id, path, multipart_id, reservation_id, created_at, \
                                         expires_at, signed_until, sweep_after, commit_lease, \
                                         committing_since, closed_at, completed_file_id, \
                                         workspace_id, container_kind, manifest";

/// The column after [`SIGNED_COLUMNS`], when a query adds `org_id`.
pub(super) const ORG_COLUMN: usize = 21;

impl FromRow for SignedUpload {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self {
            id: row.id(0)?,
            user_id: row.id(1)?,
            container_id: row.id(2)?,
            name: row.text(3)?,
            size: row.int(4)?,
            content_type: row.text(5)?,
            blob_id: row.id(6)?,
            path: row.text(7)?,
            multipart_id: row.text(8)?,
            reservation_id: row.opt_id(9)?,
            created_at: row.time(10)?,
            expires_at: row.time(11)?,
            signed_until: row.time(12)?,
            sweep_after: row.time(13)?,
            commit_lease: row.opt_id(14)?,
            committing_since: row.opt_time(15)?,
            closed_at: row.opt_time(16)?,
            completed_file_id: row.text(17)?,
            workspace_id: row.id(18)?,
            container_kind: kind_from_text(&row.text(19)?)?,
            manifest: match row.json(20, "manifest")? {
                serde_json::Value::Null => None,
                named => {
                    Some(
                        serde_json::from_value(named).map_err(|error| StoreError::Corrupt {
                            column: "manifest",
                            reason: error.to_string(),
                        })?,
                    )
                }
            },
        })
    }
}

/// Locks the open signed upload `upload_id` at [`LockRank::Upload`] and checks that the
/// commit `lease` still holds it, before the blob and the file are recorded.
pub(crate) async fn lock_and_verify_signed_lease_in_tx(
    scope: &mut Scope<'_>,
    upload_id: &str,
    lease: &str,
) -> Result<(), StoreError> {
    let mut lock =
        scope.sql("SELECT commit_lease, closed_at IS NOT NULL FROM signed_uploads WHERE id = ");
    lock.bind(Id(upload_id)).push_lock(scope.row_lock(
        LockRank::Upload,
        upload_id,
        RowLock::Update,
    ));
    let Some(row) = scope.fetch_optional(lock).await? else {
        return Err(StoreError::not_found("upload"));
    };
    if row.bool(1)? || row.opt_id(0)?.as_deref() != Some(lease) {
        return Err(StoreError::UploadBusy);
    }
    Ok(())
}

/// Closes the signed upload `upload_id` as the file `stored_name`, in the transaction
/// that records it, as [`lock_and_verify_signed_lease_in_tx`] held it. The closed row
/// stays until `keep_until`, so that a commit sent again answers with the same file.
pub(crate) async fn mark_signed_upload_completed_in_tx(
    scope: &mut Scope<'_>,
    upload_id: &str,
    lease: &str,
    stored_name: &str,
    (completed_at, keep_until): (i64, i64),
) -> Result<(), StoreError> {
    let mut upd = scope.sql("UPDATE signed_uploads SET closed_at = ");
    upd.bind(Time(completed_at))
        .push_bind(", completed_file_id = ", stored_name)
        .push_bind(", sweep_after = ", Time(keep_until))
        .push(", path = '', reservation_id = NULL, commit_lease = NULL, ")
        .push("committing_since = NULL WHERE id = ")
        .bind(Id(upload_id))
        .push_bind(" AND commit_lease = ", Id(lease));
    if scope.execute(upd).await? != 1 {
        return Err(StoreError::UploadBusy);
    }
    Ok(())
}

impl Store {
    /// Records `upload`, reserving its `size` against `storage_cap` until
    /// `reserved_until`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::StorageFull`] when the organization lacks the room,
    /// [`StoreError::InvalidPath`] for a path that is no place of the storage, or
    /// [`StoreError::Database`].
    pub async fn open_signed_upload(
        &self,
        upload: &SignedUpload,
        storage_cap: i64,
        reserved_until: i64,
    ) -> Result<SignedUpload, StoreError> {
        check_new_path(&upload.path)?;
        self.transaction(async |scope| {
            let mut created = upload.clone();
            let reservation =
                storage_quota::reserve_in_tx(scope, upload.size, storage_cap, reserved_until)
                    .await?;
            created.reservation_id = Some(reservation.id);
            let mut sql = scope.sql(["INSERT INTO signed_uploads (", SIGNED_COLUMNS, ") VALUES ("]);
            sql.bind(Id(&created.id))
                .push_bind(", ", Id(&created.user_id))
                .push_bind(", ", Id(&created.container_id))
                .push_bind(", ", &created.name)
                .push_bind(", ", created.size)
                .push_bind(", ", &created.content_type)
                .push_bind(", ", Id(&created.blob_id))
                .push_bind(", ", &created.path)
                .push_bind(", ", &created.multipart_id)
                .push_bind(
                    ", ",
                    OptId(created.reservation_id.as_deref().unwrap_or_default()),
                )
                .push_bind(", ", Time(created.created_at))
                .push_bind(", ", Time(created.expires_at))
                .push_bind(", ", Time(created.signed_until))
                .push_bind(", ", Time(created.sweep_after))
                .push_bind(", NULL, NULL, NULL, '', ", Id(&created.workspace_id))
                .push_bind(", ", created.container_kind.as_str())
                .push(", NULL)");
            scope.execute(sql).await?;
            Ok(created)
        })
        .await
    }

    /// Records `multipart_id`, the upload in parts the store opened for the open upload
    /// `upload_id`, which had none; `false` when it is closed or has one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn attach_signed_multipart(
        &self,
        upload_id: &str,
        multipart_id: &str,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("UPDATE signed_uploads SET multipart_id = ");
            sql.bind(multipart_id)
                .push_bind(" WHERE id = ", Id(upload_id))
                .push(" AND multipart_id = '' AND closed_at IS NULL");
            Ok(scope.execute(sql).await? == 1)
        })
        .await
    }

    /// Returns the signed upload `upload_id` of `user_id`, open or closed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn signed_upload(
        &self,
        upload_id: &str,
        user_id: &str,
    ) -> Result<Option<SignedUpload>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                SIGNED_COLUMNS,
                " FROM signed_uploads WHERE id = ",
            ]);
            sql.bind(Id(upload_id))
                .push_bind(" AND user_id = ", Id(user_id));
            let row = scope.fetch_optional(sql).await.or_else(ignore_invalid_id)?;
            row.as_ref().map(SignedUpload::from_row).transpose()
        })
        .await
    }

    /// Records that URLs for the open upload `upload_id` of `user_id` are signed until
    /// `signed_until`, and returns it; `None` when it is another's, closed, under a
    /// commit, or past `expires_at` at `now`: then nothing may be signed for it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn sign_signed_upload(
        &self,
        upload_id: &str,
        user_id: &str,
        now: i64,
        signed_until: i64,
    ) -> Result<Option<SignedUpload>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql =
                scope.sql("UPDATE signed_uploads SET signed_until = GREATEST(signed_until, ");
            sql.bind(Time(signed_until))
                .push_bind(") WHERE id = ", Id(upload_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_bind(
                    " AND closed_at IS NULL AND commit_lease IS NULL AND expires_at > ",
                    Time(now),
                )
                .push(" RETURNING ")
                .push(SIGNED_COLUMNS);
            let row = scope.fetch_optional(sql).await.or_else(ignore_invalid_id)?;
            row.as_ref().map(SignedUpload::from_row).transpose()
        })
        .await
    }

    /// Lets the commit `lease` take the upload `upload_id` of `user_id` at `now`, and
    /// returns the row as it then is. A closed row is returned as it is, and so is one
    /// that expired at or before `expired_before`: neither is taken. `None` when there
    /// is no such upload of the user.
    ///
    /// `manifest` is the parts the commit names: the first commit's stays on the row,
    /// and the row returned says which that was (a taking that names none, as a cancel
    /// does, leaves it).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UploadBusy`] when a commit that has been at work since
    /// `stale_before` holds it, or [`StoreError::Database`].
    pub async fn begin_signed_commit(
        &self,
        upload_id: &str,
        user_id: &str,
        (lease, manifest): (&str, Option<&[String]>),
        (now, stale_before, expired_before): (i64, i64, i64),
    ) -> Result<Option<SignedUpload>, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                SIGNED_COLUMNS,
                " FROM signed_uploads WHERE id = ",
            ]);
            sql.bind(Id(upload_id))
                .push_bind(" AND user_id = ", Id(user_id))
                .push_lock(scope.row_lock(LockRank::Upload, upload_id, RowLock::Update));
            let row = scope.fetch_optional(sql).await.or_else(ignore_invalid_id)?;
            let Some(mut upload) = row.as_ref().map(SignedUpload::from_row).transpose()? else {
                return Ok(None);
            };
            if upload.closed_at.is_some() || upload.expires_at <= expired_before {
                return Ok(Some(upload));
            }
            if upload
                .committing_since
                .is_some_and(|since| since > stale_before)
            {
                return Err(StoreError::UploadBusy);
            }
            if upload.manifest.is_none() {
                upload.manifest = manifest.map(<[String]>::to_vec);
            }
            let mut take = scope.sql("UPDATE signed_uploads SET commit_lease = ");
            take.bind(Id(lease))
                .push_bind(", committing_since = ", Time(now))
                .push_bind(", manifest = ", Param::opt_jsonb(upload.manifest.as_ref())?)
                .push_bind(" WHERE id = ", Id(upload_id));
            scope.execute(take).await?;
            upload.commit_lease = Some(lease.to_owned());
            upload.committing_since = Some(now);
            Ok(Some(upload))
        })
        .await
    }

    /// Says at `now` that the commit `lease` is still at work on `upload_id`; `false`
    /// when it no longer holds it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn refresh_signed_commit(
        &self,
        upload_id: &str,
        lease: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("UPDATE signed_uploads SET committing_since = ");
            sql.bind(Time(now))
                .push_bind(" WHERE id = ", Id(upload_id))
                .push_bind(" AND commit_lease = ", Id(lease))
                .push(" AND closed_at IS NULL");
            Ok(scope.execute(sql).await? == 1)
        })
        .await
    }

    /// Lets go of the open upload `upload_id` that the commit `lease` holds, for a
    /// commit sent again to take; `false` when the lease no longer holds it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn release_signed_commit(
        &self,
        upload_id: &str,
        lease: &str,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "UPDATE signed_uploads SET commit_lease = NULL, committing_since = NULL WHERE id = ",
            );
            sql.bind(Id(upload_id))
                .push_bind(" AND commit_lease = ", Id(lease))
                .push(" AND closed_at IS NULL");
            Ok(scope.execute(sql).await? == 1)
        })
        .await
    }

    /// Gives up the open upload `upload_id` that the commit `lease` holds: closes it at
    /// `now` with no file, frees its reservation, and keeps the row until `keep_until`.
    /// Returns `false` when the lease no longer holds it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    pub async fn give_up_signed_upload(
        &self,
        upload_id: &str,
        lease: &str,
        (now, keep_until): (i64, i64),
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut sql =
                scope.sql("SELECT reservation_id, org_id FROM signed_uploads WHERE id = ");
            sql.bind(Id(upload_id))
                .push_bind(" AND commit_lease = ", Id(lease))
                .push(" AND closed_at IS NULL")
                .push_lock(scope.row_lock(LockRank::Upload, upload_id, RowLock::Update));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(false);
            };
            close_without_file(scope, upload_id, (now, keep_until)).await?;
            if let Some(reservation) = row.opt_id(0)? {
                storage_quota::release_in_tx(scope, &reservation, Some(&row.id(1)?)).await?;
            }
            Ok(true)
        })
        .await
    }

    /// Returns at most `limit` signed uploads of every organization whose time to be
    /// swept came at `now`, the longest waiting first, leaving those a commit has been
    /// at work on since `stale_before`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    #[expect(
        clippy::disallowed_methods,
        reason = "sweeps signed uploads of every organization"
    )]
    pub async fn signed_uploads_to_sweep(
        &self,
        (now, stale_before): (i64, i64),
        limit: i64,
    ) -> Result<Vec<SignedUpload>, StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql([
                    "SELECT ",
                    SIGNED_COLUMNS,
                    " FROM signed_uploads WHERE sweep_after <= ",
                ]);
                sql.bind(Time(now))
                    .push_bind(
                        " AND (committing_since IS NULL OR committing_since <= ",
                        Time(stale_before),
                    )
                    .push_bind(") ORDER BY sweep_after LIMIT ", limit);
                scope.all(sql).await
            })
            .await
    }

    /// Deletes the signed upload `upload_id` if its time to be swept came at `now` and
    /// no commit has been at work on it since `stale_before`, freeing its reservation,
    /// and returns it as it was.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    #[expect(
        clippy::disallowed_methods,
        reason = "sweeps signed uploads of every organization"
    )]
    pub async fn delete_signed_upload(
        &self,
        upload_id: &str,
        (now, stale_before): (i64, i64),
    ) -> Result<Option<SignedUpload>, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut sql = scope.sql([
                    "SELECT ",
                    SIGNED_COLUMNS,
                    ", org_id FROM signed_uploads WHERE id = ",
                ]);
                sql.bind(Id(upload_id))
                    .push_bind(" AND sweep_after <= ", Time(now))
                    .push_bind(
                        " AND (committing_since IS NULL OR committing_since <= ",
                        Time(stale_before),
                    )
                    .push(")")
                    .push_lock(scope.row_lock(LockRank::Upload, upload_id, RowLock::Update));
                let Some(row) = scope.fetch_optional(sql).await? else {
                    return Ok(None);
                };
                let (upload, org_id) = (SignedUpload::from_row(&row)?, row.id(ORG_COLUMN)?);
                let mut del = scope.sql("DELETE FROM signed_uploads WHERE id = ");
                del.bind(Id(upload_id));
                scope.execute(del).await?;
                if let Some(reservation) = &upload.reservation_id {
                    storage_quota::release_in_tx(scope, reservation, Some(&org_id)).await?;
                }
                Ok(Some(upload))
            })
            .await
    }

    /// Moves the signed upload `upload_id`, which the sweep failed on, to `sweep_after`,
    /// behind the others.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`].
    #[expect(
        clippy::disallowed_methods,
        reason = "sweeps signed uploads of every organization"
    )]
    pub async fn defer_signed_sweep(
        &self,
        upload_id: &str,
        sweep_after: i64,
    ) -> Result<(), StoreError> {
        self.system()
            .with_conn(async |scope| {
                let mut sql = scope.sql("UPDATE signed_uploads SET sweep_after = ");
                sql.bind(Time(sweep_after))
                    .push_bind(" WHERE id = ", Id(upload_id));
                scope.execute(sql).await?;
                Ok(())
            })
            .await
    }
}

/// Closes the locked upload `upload_id` with no file at `now`, kept until `keep_until`.
async fn close_without_file(
    scope: &mut Scope<'_>,
    upload_id: &str,
    (now, keep_until): (i64, i64),
) -> Result<(), StoreError> {
    let mut upd = scope.sql("UPDATE signed_uploads SET closed_at = ");
    upd.bind(Time(now))
        .push_bind(", sweep_after = ", Time(keep_until))
        .push(", path = '', reservation_id = NULL, commit_lease = NULL, committing_since = NULL")
        .push_bind(" WHERE id = ", Id(upload_id));
    scope.execute(upd).await?;
    Ok(())
}
