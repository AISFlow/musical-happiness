//! What every organization holds of the file storage: the upload sessions that are open,
//! and which objects something holds. Each reads in the reach its caller took.

use std::collections::BTreeSet;

use crate::db::{Id, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects::LooseState;
use crate::uploads::{OPEN_SESSIONS_AT, OpenUploads, UploadUsage};

/// What [`Store::open_uploads`](crate::Store::open_uploads) counts.
pub(super) async fn open_uploads_in(
    scope: &mut Scope<'_>,
    now: i64,
) -> Result<OpenUploads, StoreError> {
    let mut sql = scope.sql([
        "SELECT CAST(COUNT(*) AS BIGINT), CAST(COALESCE(SUM(size), 0) AS BIGINT)",
        OPEN_SESSIONS_AT,
    ]);
    sql.bind(Time(now));
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    Ok(OpenUploads {
        sessions: row.int(0)?,
        bytes: row.int(1)?,
    })
}

/// What [`Store::upload_usage`](crate::Store::upload_usage) counts.
pub(super) async fn upload_usage_in(
    scope: &mut Scope<'_>,
    user_id: &str,
    now: i64,
) -> Result<UploadUsage, StoreError> {
    let mut sql = scope.sql("SELECT CAST(COALESCE(SUM(CASE WHEN user_id = ");
    sql.bind(Id(user_id))
        .push(" THEN 1 ELSE 0 END), 0) AS BIGINT), CAST(COALESCE(SUM(CASE WHEN user_id = ")
        .bind(Id(user_id))
        .push(" THEN size ELSE 0 END), 0) AS BIGINT), CAST(COALESCE(SUM(size), 0) AS BIGINT)")
        .push(OPEN_SESSIONS_AT)
        .bind(Time(now));
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    Ok(UploadUsage {
        user_sessions: row.int(0)?,
        user_bytes: row.int(1)?,
        server_bytes: row.int(2)?,
    })
}

/// The places among `paths`, each spelled as the storage takes it, that
/// [`Store::held_objects`](crate::Store::held_objects) finds held.
pub(super) async fn held_objects_in(
    scope: &mut Scope<'_>,
    paths: &[&str],
    except_upload: Option<&str>,
) -> Result<BTreeSet<String>, StoreError> {
    let mut held = BTreeSet::new();
    let trashed_path = scope.json_element_text("f", "path");
    let trashed_files = scope.json_elements("d.files", "f");
    let mut sql = scope.sql("SELECT path FROM files WHERE path IN (");
    sql.bind_list(paths.iter().copied())
        .push(") UNION SELECT ")
        .push(&trashed_path)
        .push(" FROM deleted_containers AS d, ")
        .push(&trashed_files)
        .push(" WHERE ")
        .push(&trashed_path)
        .push(" IN (")
        .bind_list(paths.iter().copied())
        .push(") UNION SELECT path FROM file_versions WHERE path IN (")
        .bind_list(paths.iter().copied())
        .push(") UNION SELECT path FROM loose_objects WHERE path IN (")
        .bind_list(paths.iter().copied())
        .push_bind(") AND state = ", LooseState::Writing.as_str())
        .push(" UNION SELECT path FROM signed_uploads WHERE path IN (")
        .bind_list(paths.iter().copied())
        .push(") UNION SELECT path FROM uploads WHERE path IN (")
        .bind_list(paths.iter().copied())
        .push(")");
    if let Some(upload_id) = except_upload {
        sql.push_bind(" AND id <> ", Id(upload_id));
    }
    for row in scope.fetch_all(sql).await? {
        held.insert(row.text(0)?);
    }
    held.extend(crate::blobs::held_blob_paths(scope, paths).await?);
    Ok(held)
}
