//! Atomic per-organization logical storage accounting and byte reservations.
//!
//! # Reservation Contract (shared by HTTP uploads, TUS v1.0.0, WebDAV `PUT`, and copies)
//!
//! Every upload or copy path that consumes organization logical storage reserves room
//! before writing bytes and either settles or releases the reservation when finished:
//!
//! 1. **[`Store::reserve_storage`]** — atomically adds `bytes` to `org_storage.reserved_bytes`
//!    via one conditional
//!    `UPDATE org_storage SET reserved_bytes = reserved_bytes + $n WHERE org_id = $org AND used_bytes + reserved_bytes + $n <= $cap RETURNING ...`
//!    and inserts a matching row in `storage_reservations` with `expires_at`. Concurrent
//!    connections racing for the last room serialize on `org_storage`; only one succeeds
//!    and the loser receives [`StoreError::StorageFull`].
//! 2. **[`Store::grow_storage_reservation`]** — increments an existing reservation for streams
//!    whose length was not declared up front, using the same conditional `UPDATE`.
//! 3. **[`Store::settle_storage_reservation`]** — converts a reservation into `used_bytes`
//!    atomically (deletes the reservation row, subtracts held bytes from `reserved_bytes`,
//!    and adds `actual_used_bytes` to `used_bytes`).
//! 4. **[`Store::release_storage_reservation`]** — idempotently deletes the reservation row
//!    and returns its bytes from `reserved_bytes` on abort, cancellation, 413/460/507,
//!    TUS `DELETE`, or timeout.
//!
//! Bytes counted here are **logical** bytes (what the organization sees across live files,
//! version history, and trashed containers), never physical deduplicated object bytes.

use std::collections::BTreeMap;

use fvoci_model::new_id;

use crate::Store;
use crate::db::{Bound, Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;

/// Current logical byte counters of one organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OrgStorageCounters {
    /// Committed logical bytes across live files, versions, and trashed containers.
    pub used_bytes: i64,
    /// Bytes currently held by active `storage_reservations`.
    pub reserved_bytes: i64,
}

impl OrgStorageCounters {
    /// Total logical bytes counted against the organization's storage cap (`used + reserved`).
    #[must_use]
    pub const fn total_bytes(self) -> i64 {
        self.used_bytes.saturating_add(self.reserved_bytes)
    }
}

/// Active storage reservation `(id, cap)` settled atomically inside a commit transaction.
#[derive(Debug, Clone, Copy)]
pub struct SettleReservation<'a> {
    /// Identifier of the active row in `storage_reservations`.
    pub id: &'a str,
    /// Effective organization logical storage ceiling in bytes.
    pub cap: i64,
}

impl<'a> SettleReservation<'a> {
    /// The reservation `id`, to settle within `cap`.
    #[must_use]
    pub const fn new(id: &'a str, cap: i64) -> Self {
        Self { id, cap }
    }
}

/// Active byte reservation issued by [`Store::reserve_storage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageReservation {
    /// UUID key in `storage_reservations.id`.
    pub id: String,
    /// Logical bytes currently held by this reservation.
    pub bytes: i64,
    /// Expiration timestamp in milliseconds since the Unix epoch.
    pub expires_at: i64,
}

/// Summary of expired reservations reclaimed by [`Store::reap_expired_reservations`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReapedReservations {
    /// Number of expired reservation rows deleted.
    pub count: u64,
    /// Total reserved bytes returned to organizations.
    pub bytes: i64,
}

/// Summary of the housekeeping counter drift reconciliation pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageDriftReport {
    /// Number of organizations checked.
    pub orgs_checked: u64,
    /// Number of organizations whose `org_storage` counters had drift and were fixed.
    pub orgs_fixed: u64,
    /// Signed sum of `(expected_used - observed_used)` across all organizations.
    pub used_drift_bytes: i64,
    /// Signed sum of `(expected_reserved - observed_reserved)` across all organizations.
    pub reserved_drift_bytes: i64,
    /// Sum of `|used_drift| + |reserved_drift|` across all organizations.
    pub total_abs_drift_bytes: i64,
}

/// Seeds the zeroed `org_storage` row for a newly created organization in the caller's tx.
pub(crate) async fn init_org_storage(scope: &mut Scope<'_>, org: Bound) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let mut sql = scope
        .sql("INSERT INTO org_storage (org_id, used_bytes, reserved_bytes, updated_at) VALUES (");
    sql.bind(org)
        .push_bind(", 0, 0, ", Time(now))
        .push(") ON CONFLICT (org_id) DO NOTHING");
    scope.execute(sql).await?;
    Ok(())
}

/// Adjusts `org_storage.used_bytes` by signed `delta` in the caller's transaction.
pub(crate) async fn adjust_used_bytes_in_tx(
    scope: &mut Scope<'_>,
    org_id: Option<&str>,
    delta: i64,
) -> Result<(), StoreError> {
    if delta == 0 {
        return Ok(());
    }
    let org: Bound = match org_id {
        Some(id) => Id(id).into(),
        None => scope.org()?.into(),
    };
    let mut sql = scope.sql("UPDATE org_storage SET used_bytes = GREATEST(0, used_bytes + ");
    sql.bind(delta)
        .push_bind("), updated_at = ", Time(scope.now_millis()))
        .push_bind(" WHERE org_id = ", org);
    scope.execute(sql).await?;
    Ok(())
}

/// Atomically reserves `bytes` against `cap` inside the caller's transaction.
pub(crate) async fn reserve_in_tx(
    scope: &mut Scope<'_>,
    bytes: i64,
    cap: i64,
    expires_at: i64,
) -> Result<StorageReservation, StoreError> {
    let bytes = bytes.max(0);
    let org = scope.org()?;
    let now = scope.now_millis();
    let mut sql = scope.sql("UPDATE org_storage SET reserved_bytes = reserved_bytes + ");
    sql.bind(bytes)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE org_id = ", org)
        .push_bind(
            " AND used_bytes::numeric + reserved_bytes::numeric + ",
            bytes,
        )
        .push_bind("::numeric <= ", cap)
        .push("::numeric RETURNING used_bytes, reserved_bytes");
    if scope.fetch_optional(sql).await?.is_none() {
        return Err(StoreError::StorageFull { limit: cap });
    }
    let id = new_id();
    let mut ins =
        scope.sql("INSERT INTO storage_reservations (id, bytes, created_at, expires_at) VALUES (");
    ins.bind(Id(&id))
        .push_bind(", ", bytes)
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(expires_at))
        .push(")");
    scope.execute(ins).await?;
    Ok(StorageReservation {
        id,
        bytes,
        expires_at,
    })
}

/// Converts reservation `reservation_id` into `actual_used_bytes` inside the caller's tx.
pub(crate) async fn settle_in_tx(
    scope: &mut Scope<'_>,
    reservation_id: &str,
    actual_used_bytes: i64,
    cap: i64,
) -> Result<(), StoreError> {
    let actual = actual_used_bytes.max(0);
    let org = scope.org()?;
    let mut del = scope.sql("DELETE FROM storage_reservations WHERE id = ");
    del.bind(Id(reservation_id)).push(" RETURNING bytes");
    let held: i64 = scope
        .first(del)
        .await?
        .ok_or_else(|| StoreError::not_found("storage_reservation"))?;
    let mut upd =
        scope.sql("UPDATE org_storage SET reserved_bytes = GREATEST(0, reserved_bytes - ");
    upd.bind(held)
        .push_bind("), used_bytes = used_bytes + ", actual)
        .push_bind(", updated_at = ", Time(scope.now_millis()))
        .push_bind(" WHERE org_id = ", org);
    if actual > held {
        upd.push_bind(
            " AND used_bytes::numeric + GREATEST(0, reserved_bytes - ",
            held,
        )
        .push_bind(")::numeric + ", actual)
        .push_bind("::numeric <= ", cap)
        .push("::numeric");
    }
    upd.push(" RETURNING used_bytes");
    if scope.fetch_optional(upd).await?.is_none() {
        return Err(StoreError::StorageFull { limit: cap });
    }
    Ok(())
}

/// Idempotently releases reservation `reservation_id` inside the caller's tx.
pub(crate) async fn release_in_tx(
    scope: &mut Scope<'_>,
    reservation_id: &str,
    org_id: Option<&str>,
) -> Result<bool, StoreError> {
    let mut del = scope.sql("DELETE FROM storage_reservations WHERE id = ");
    del.bind(Id(reservation_id))
        .push(" RETURNING bytes, org_id");
    let Some(row) = scope.fetch_optional(del).await? else {
        return Ok(false);
    };
    let held = row.int(0)?;
    let resolved_org = match org_id {
        Some(id) => id.to_owned(),
        None => row.id(1)?,
    };
    if held > 0 {
        let mut upd =
            scope.sql("UPDATE org_storage SET reserved_bytes = GREATEST(0, reserved_bytes - ");
        upd.bind(held)
            .push_bind("), updated_at = ", Time(scope.now_millis()))
            .push_bind(" WHERE org_id = ", Id(&resolved_org));
        scope.execute(upd).await?;
    }
    Ok(true)
}

impl Store {
    /// Returns the organization's logical `used_bytes` and `reserved_bytes` in O(1).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn org_storage_counters(&self) -> Result<OrgStorageCounters, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql =
                scope.sql("SELECT used_bytes, reserved_bytes FROM org_storage WHERE org_id = ");
            sql.bind(org);
            match scope.fetch_optional(sql).await? {
                Some(row) => Ok(OrgStorageCounters {
                    used_bytes: row.int(0)?,
                    reserved_bytes: row.int(1)?,
                }),
                None => Ok(OrgStorageCounters::default()),
            }
        })
        .await
    }

    /// Atomically reserves `bytes` of logical storage against `cap` until `expires_at`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::StorageFull`], or
    /// [`StoreError::Database`].
    pub async fn reserve_storage(
        &self,
        bytes: i64,
        cap: i64,
        expires_at: i64,
    ) -> Result<StorageReservation, StoreError> {
        self.transaction(async |scope| reserve_in_tx(scope, bytes, cap, expires_at).await)
            .await
    }

    /// Extends an existing reservation by `extra_bytes` against `cap`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::StorageFull`], or
    /// [`StoreError::Database`].
    pub async fn grow_storage_reservation(
        &self,
        reservation_id: &str,
        extra_bytes: i64,
        cap: i64,
    ) -> Result<i64, StoreError> {
        if extra_bytes <= 0 {
            return Ok(0);
        }
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut lock = scope.sql("SELECT bytes FROM storage_reservations WHERE id = ");
            lock.bind(Id(reservation_id)).push_lock(scope.row_lock(
                LockRank::OrgStorage,
                reservation_id,
                RowLock::Update,
            ));
            let current: i64 = scope
                .first(lock)
                .await?
                .ok_or_else(|| StoreError::not_found("storage_reservation"))?;
            let mut upd = scope.sql("UPDATE org_storage SET reserved_bytes = reserved_bytes + ");
            upd.bind(extra_bytes)
                .push_bind(", updated_at = ", Time(scope.now_millis()))
                .push_bind(" WHERE org_id = ", org)
                .push_bind(
                    " AND used_bytes::numeric + reserved_bytes::numeric + ",
                    extra_bytes,
                )
                .push_bind("::numeric <= ", cap)
                .push("::numeric RETURNING reserved_bytes");
            if scope.fetch_optional(upd).await?.is_none() {
                return Err(StoreError::StorageFull { limit: cap });
            }
            let next = current.saturating_add(extra_bytes);
            let mut upd_res = scope.sql("UPDATE storage_reservations SET bytes = ");
            upd_res
                .bind(next)
                .push_bind(" WHERE id = ", Id(reservation_id));
            scope.execute(upd_res).await?;
            Ok(next)
        })
        .await
    }

    /// Settles `reservation_id`, converting its reserved bytes into `actual_used_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::StorageFull`], or
    /// [`StoreError::Database`].
    pub async fn settle_storage_reservation(
        &self,
        reservation_id: &str,
        actual_used_bytes: i64,
        cap: i64,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            settle_in_tx(scope, reservation_id, actual_used_bytes, cap).await
        })
        .await
    }

    /// Idempotently releases `reservation_id`, returning its bytes from `reserved_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    pub async fn release_storage_reservation(
        &self,
        reservation_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| release_in_tx(scope, reservation_id, None).await)
            .await
    }

    /// Reaps expired `storage_reservations` older than `now` across all organizations.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    #[expect(
        clippy::disallowed_methods,
        reason = "reaps expired storage reservations across orgs during housekeeping"
    )]
    pub async fn reap_expired_reservations(
        &self,
        now: i64,
    ) -> Result<ReapedReservations, StoreError> {
        self.system()
            .transaction(async |scope| {
                let mut del =
                    scope.sql("DELETE FROM storage_reservations AS r WHERE r.expires_at <= ");
                del.bind(Time(now)).push(
                    " AND NOT EXISTS (SELECT 1 FROM uploads AS u \
                           WHERE u.org_id = r.org_id AND u.reservation_id = r.id) \
                           RETURNING r.org_id, r.bytes",
                );
                let rows = scope.fetch_all(del).await?;
                if rows.is_empty() {
                    return Ok(ReapedReservations::default());
                }
                let mut by_org: BTreeMap<String, i64> = BTreeMap::new();
                let mut total_bytes = 0_i64;
                for row in &rows {
                    let bytes = row.int(1)?;
                    total_bytes = total_bytes.saturating_add(bytes);
                    *by_org.entry(row.id(0)?).or_default() += bytes;
                }
                let ts = scope.now_millis();
                for (org_id, bytes) in by_org {
                    if bytes > 0 {
                        let mut upd = scope.sql(
                            "UPDATE org_storage SET reserved_bytes = GREATEST(0, reserved_bytes - ",
                        );
                        upd.bind(bytes)
                            .push_bind("), updated_at = ", Time(ts))
                            .push_bind(" WHERE org_id = ", Id(&org_id));
                        scope.execute(upd).await?;
                    }
                }
                Ok(ReapedReservations {
                    count: u64::try_from(rows.len()).unwrap_or(u64::MAX),
                    bytes: total_bytes,
                })
            })
            .await
    }

    /// Recomputes `org_storage` counters from source tables across all organizations,
    /// fixes any drift under per-organization row locks, and reports the drift observed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on query failure.
    #[expect(
        clippy::disallowed_methods,
        reason = "reconciles org_storage counters across orgs during housekeeping"
    )]
    pub async fn recompute_all_org_storage(&self) -> Result<StorageDriftReport, StoreError> {
        let org_ids: Vec<String> = self
            .system()
            .with_conn(async |scope| {
                scope
                    .all(scope.sql("SELECT id FROM organizations ORDER BY id"))
                    .await
            })
            .await?;
        let mut report = StorageDriftReport::default();
        for org_id in org_ids {
            report.orgs_checked += 1;
            let (used_drift, reserved_drift) = self
                .system()
                .transaction(async |scope| reconcile_one_org(scope, &org_id).await)
                .await?;
            if used_drift != 0 || reserved_drift != 0 {
                report.orgs_fixed += 1;
                report.used_drift_bytes = report.used_drift_bytes.saturating_add(used_drift);
                report.reserved_drift_bytes =
                    report.reserved_drift_bytes.saturating_add(reserved_drift);
                report.total_abs_drift_bytes = report
                    .total_abs_drift_bytes
                    .saturating_add(used_drift.unsigned_abs().try_into().unwrap_or(i64::MAX))
                    .saturating_add(reserved_drift.unsigned_abs().try_into().unwrap_or(i64::MAX));
            }
        }
        Ok(report)
    }
}

/// Recomputes one organization's `org_storage` counters in one snapshot query and applies the delta.
async fn reconcile_one_org(scope: &mut Scope<'_>, org_id: &str) -> Result<(i64, i64), StoreError> {
    init_org_storage(scope, Id(org_id).into()).await?;
    let mut sql = scope.sql(
        "SELECT s.used_bytes, s.reserved_bytes, \
         CAST(COALESCE((SELECT SUM(f.size) FROM files AS f WHERE f.org_id = s.org_id \
           AND NOT EXISTS (SELECT 1 FROM file_versions AS fv \
             WHERE fv.org_id = f.org_id AND fv.file_id = f.id AND fv.version = f.version)), 0) + \
           COALESCE((SELECT SUM(fv.size) FROM file_versions AS fv WHERE fv.org_id = s.org_id), 0) + \
           COALESCE((SELECT SUM(dn.size) FROM dav_nodes AS dn \
             WHERE dn.org_id = s.org_id AND dn.kind = 'resource'), 0) + \
           COALESCE((SELECT SUM(COALESCE((tf->>'size')::bigint, 0)) \
             FROM deleted_containers AS d, jsonb_array_elements(d.files) AS tf \
             WHERE d.org_id = s.org_id AND NOT EXISTS (SELECT 1 FROM file_versions AS fv \
               WHERE fv.org_id = d.org_id AND fv.file_id = NULLIF(tf->>'id', '')::uuid \
                 AND fv.version = COALESCE((tf->>'version')::bigint, 1))), 0) AS BIGINT), \
         CAST(COALESCE((SELECT SUM(r.bytes) FROM storage_reservations AS r \
           WHERE r.org_id = s.org_id), 0) AS BIGINT) \
         FROM org_storage AS s WHERE s.org_id = ",
    );
    sql.bind(Id(org_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok((0, 0));
    };
    let (snap_used, snap_reserved) = (row.int(0)?, row.int(1)?);
    let (exp_used, exp_reserved) = (row.int(2)?, row.int(3)?);
    let (used_drift, reserved_drift) = (
        exp_used.saturating_sub(snap_used),
        exp_reserved.saturating_sub(snap_reserved),
    );
    if used_drift != 0 || reserved_drift != 0 {
        let mut upd = scope.sql("UPDATE org_storage SET used_bytes = GREATEST(0, used_bytes + ");
        upd.bind(used_drift)
            .push_bind(
                "), reserved_bytes = GREATEST(0, reserved_bytes + ",
                reserved_drift,
            )
            .push_bind("), updated_at = ", Time(scope.now_millis()))
            .push_bind(" WHERE org_id = ", Id(org_id));
        scope.execute(upd).await?;
    }
    Ok((used_drift, reserved_drift))
}
