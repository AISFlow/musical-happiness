//! The recount of an organization's storage from what it keeps: its files, their
//! versions, the files of deleted containers kept for restore, the covers of its catalog
//! entries and of its pages and boards, and the blobs its imports staged for files yet
//! to be recorded, each counted at its logical size.

use super::init_org_storage;
use crate::catalogs;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// Recomputes one organization's `org_storage` counters in a single lock-free MVCC
/// snapshot query and applies only the observed delta in a short `UPDATE`, avoiding
/// holding `org_storage FOR UPDATE` across full scans of `files` and `file_versions`.
pub(super) async fn reconcile_one_org(
    scope: &mut Scope<'_>,
    org_id: &str,
) -> Result<(i64, i64), StoreError> {
    init_org_storage(scope, Id(org_id).into()).await?;
    let mut sql = scope.sql(
        "SELECT s.used_bytes, s.reserved_bytes, \
         CAST(COALESCE((SELECT SUM(f.size) FROM files AS f WHERE f.org_id = ",
    );
    sql.bind(Id(org_id))
        .push(
            " AND NOT EXISTS (SELECT 1 FROM file_versions AS fv \
              WHERE fv.org_id = f.org_id AND fv.file_id = f.id AND fv.version = f.version)), 0) + \
              COALESCE((SELECT SUM(fv.size) FROM file_versions AS fv WHERE fv.org_id = ",
        )
        .bind(Id(org_id))
        .push(
            "), 0) + COALESCE((SELECT SUM(dn.size) FROM dav_nodes AS dn WHERE dn.org_id = ",
        )
        .bind(Id(org_id))
        .push(
            " AND dn.kind = 'resource'), 0) + COALESCE((SELECT SUM(COALESCE((tf->>'size')::bigint, 0)) \
              FROM deleted_containers AS d, jsonb_array_elements(d.files) AS tf \
              WHERE d.org_id = ",
        )
        .bind(Id(org_id))
        .push(
            " AND NOT EXISTS (SELECT 1 FROM file_versions AS fv \
              WHERE fv.org_id = d.org_id AND fv.file_id = NULLIF(tf->>'id', '')::uuid \
                AND fv.version = COALESCE((tf->>'version')::bigint, 1))), 0) + ",
        )
        .push(catalogs::COVER_BYTES_OF_ORG)
        .bind(Id(org_id))
        .push(
            "), 0) + COALESCE((SELECT SUM(pa.cover_size) FROM page_appearances AS pa \
              WHERE pa.cover_kind = 'blob' AND pa.org_id = ",
        )
        .bind(Id(org_id))
        .push(
            "), 0) + COALESCE((SELECT SUM(b.size) FROM staged_blob_refs AS sr \
              JOIN blobs AS b ON b.org_id = sr.org_id AND b.blob_id = sr.blob_id \
              WHERE sr.org_id = ",
        )
        .bind(Id(org_id))
        .push(
            "), 0) AS BIGINT), \
         CAST(COALESCE((SELECT SUM(r.bytes) FROM storage_reservations AS r WHERE r.org_id = ",
        )
        .bind(Id(org_id))
        .push("), 0) AS BIGINT) FROM org_storage AS s WHERE s.org_id = ")
        .bind(Id(org_id));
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
