//! Head-row updates and retention pruning for `file_versions`.

use crate::db::{Id, OptId, Scope, Time};
use crate::error::StoreError;
use crate::loose_objects;

/// Fields written back to `files` when a new version becomes the current head.
pub(super) struct HeadUpdate<'a> {
    pub(super) file_id: &'a str,
    pub(super) prev_version: i64,
    pub(super) next_version: i64,
    pub(super) path: &'a str,
    pub(super) size: i64,
    pub(super) updated_at: i64,
    pub(super) search_text: &'a str,
    pub(super) search_text_extracted: bool,
    pub(super) search_text_truncated: bool,
    pub(super) blob_id: Option<&'a str>,
}

/// Deletes versions `<= cutoff` of `file_id`, dooming legacy objects and recording `-1`
/// blob reference deltas into `blob_deltas`, returning the pruned byte total.
pub(super) async fn prune_old_versions(
    scope: &mut Scope<'_>,
    file_id: &str,
    org_id: Option<&str>,
    cutoff: i64,
    blob_deltas: &mut Vec<(String, Option<String>, i64)>,
) -> Result<i64, StoreError> {
    let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id = ");
    sql.bind(Id(file_id))
        .push_bind(" AND version <= ", cutoff)
        .push(" RETURNING path, size, blob_id");
    let mut doomed = Vec::new();
    let mut pruned_bytes = 0_i64;
    for row in scope.fetch_all(sql).await? {
        pruned_bytes = pruned_bytes.saturating_add(row.int(1)?);
        let row_org = org_id.map(str::to_owned);
        if let Some(blob_id) = row.opt_id(2)? {
            blob_deltas.push((blob_id, row_org, -1));
        } else {
            doomed.push((row.text(0)?, row_org));
        }
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(pruned_bytes)
}

/// Advances the `files` head record to the newly inserted version row.
pub(super) async fn update_file_head(
    scope: &mut Scope<'_>,
    update: &HeadUpdate<'_>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE files SET version = ");
    sql.bind(update.next_version)
        .push_bind(", path = ", update.path)
        .push_bind(", size = ", update.size)
        .push_bind(", updated_at = ", Time(update.updated_at))
        .push_bind(", search_text = ", update.search_text)
        .push_bind(", search_text_extracted = ", update.search_text_extracted)
        .push_bind(", search_text_truncated = ", update.search_text_truncated)
        .push_bind(", blob_id = ", OptId(update.blob_id.unwrap_or_default()))
        .push_bind(" WHERE id = ", Id(update.file_id))
        .push_bind(" AND version = ", update.prev_version);
    if scope.execute(sql).await? != 1 {
        return Err(StoreError::Corrupt {
            column: "version",
            reason: format!(
                "the record of file {} changed while it was held",
                update.file_id
            ),
        });
    }
    Ok(())
}

/// How many records one statement of [`forget`] names.
const FORGET_BATCH: usize = 300;

/// Per-file version byte sums and blob references collected by [`forget`].
pub(crate) struct ForgottenVersions {
    pub(crate) bytes_by_file: std::collections::HashMap<String, i64>,
    pub(crate) blob_refs: Vec<(String, Option<String>)>,
}

/// Forgets the versions of files whose records go for good, returning per-file version
/// byte sums and blob references so the caller can run one sorted `LockRank::Blob` pass.
pub(crate) async fn forget(
    scope: &mut Scope<'_>,
    file_ids: &[&str],
) -> Result<ForgottenVersions, StoreError> {
    let org = loose_objects::org_column(scope);
    let mut bytes_by_file = std::collections::HashMap::new();
    let mut blob_refs = Vec::new();
    for batch in file_ids.chunks(FORGET_BATCH) {
        let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id IN (");
        sql.bind_list(batch.iter().map(|id| Id(id)))
            .push(") RETURNING file_id, path, size, blob_id");
        if let Some(column) = org {
            sql.push([", ", column]);
        }
        let mut doomed = Vec::new();
        for row in scope.fetch_all(sql).await? {
            let file_id = row.id(0)?;
            let size = row.int(2)?;
            *bytes_by_file.entry(file_id).or_insert(0) += size;
            let row_org = org.map(|_| row.id(4)).transpose()?;
            if let Some(blob_id) = row.opt_id(3)? {
                blob_refs.push((blob_id, row_org));
            } else {
                doomed.push((row.text(1)?, row_org));
            }
        }
        loose_objects::doom(scope, &doomed).await?;
    }
    Ok(ForgottenVersions {
        bytes_by_file,
        blob_refs,
    })
}
