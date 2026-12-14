//! Head-row updates and retention pruning for `file_versions`.

use crate::db::{Id, OptId, Scope, Sql, Time};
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

/// Locks every `blobs` row touched by a version write (old head, new version, and any
/// versions `<= cutoff` about to be pruned) in one sorted `LockRank::Blob` `FOR UPDATE`
/// pass before `INSERT`/`UPDATE` on `file_versions` or `files`, preventing PostgreSQL
/// `FOR KEY SHARE` -> `FOR UPDATE` upgrade deadlocks on shared blobs.
pub(super) async fn lock_version_blobs(
    scope: &mut Scope<'_>,
    file_id: &str,
    old_blob: Option<&str>,
    new_blob: Option<&str>,
    cutoff: i64,
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    let mut sql = scope.sql("SELECT blob_id FROM file_versions WHERE file_id = ");
    sql.bind(Id(file_id))
        .push_bind(" AND version <= ", cutoff)
        .push(" AND blob_id IS NOT NULL");
    let pruned: Vec<String> = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect::<Result<_, _>>()?;
    let mut lock_ids: Vec<&str> = pruned.iter().map(String::as_str).collect();
    lock_ids.extend(old_blob);
    lock_ids.extend(new_blob);
    let locked = crate::blobs::lock_blobs_in_tx(scope, &lock_ids).await?;
    if let Some(id) = new_blob
        && !locked.iter().any(|(blob_id, _, _, _)| blob_id == id)
    {
        return Err(StoreError::not_found("blob"));
    }
    Ok(locked)
}

/// Deletes versions `<= cutoff` of `file_id`, dooming direct `FileKey` objects and
/// recording `-1` blob reference deltas into `blob_deltas`, returning the pruned byte total.
///
/// A version a revision seal names stays, past the count kept, as a sealed body version
/// does: its bytes are what the seal is verified against. It is found by equality on
/// the key of `wiki_revision_seal_files`, which an index answers behind the wall. The
/// caller holds the file's board, as the seal's transaction does
/// ([`crate::Store::create_wiki_revision_seal`]), so a seal either committed before this
/// statement and is seen, or is made after.
pub(super) async fn prune_old_versions(
    scope: &mut Scope<'_>,
    file_id: &str,
    org_id: Option<&str>,
    cutoff: i64,
    blob_deltas: &mut Vec<(String, Option<String>, i64)>,
) -> Result<i64, StoreError> {
    let mut doomed = Vec::new();
    let mut pruned_bytes = 0_i64;
    for row in scope.fetch_all(pruning(scope, file_id, cutoff)).await? {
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

/// The statement of [`prune_old_versions`]: the versions `<= cutoff` of `file_id` that
/// no revision seal names go.
fn pruning(scope: &Scope<'_>, file_id: &str, cutoff: i64) -> Sql {
    let mut sql = scope.sql("DELETE FROM file_versions WHERE file_id = ");
    sql.bind(Id(file_id))
        .push_bind(" AND version <= ", cutoff)
        .push(
            " AND NOT EXISTS (SELECT 1 FROM wiki_revision_seal_files AS f \
             WHERE f.org_id = file_versions.org_id AND f.file_id = file_versions.file_id \
             AND f.file_version = file_versions.version)",
        )
        .push(" RETURNING path, size, blob_id");
    sql
}

#[cfg(any(test, feature = "test-util"))]
impl crate::Store {
    /// How the database prunes the versions `<= cutoff` of `file_id` through this
    /// handle, where it is not to scan a table whole (`enable_seqscan` off): the lines of
    /// the plan of the very statement a write runs, as it ran. The statement runs, and
    /// what it deletes goes with no object doomed and no byte counted, so the tests ask
    /// at a cutoff whose versions are all sealed. For the test that a sealed version is
    /// found by the key of `wiki_revision_seal_files` behind the wall.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn plan_of_a_prune(
        &self,
        file_id: &str,
        cutoff: i64,
    ) -> Result<Vec<String>, StoreError> {
        self.transaction(async |scope| {
            let off = scope.sql_unchecked("SET LOCAL enable_seqscan = off");
            scope.execute(off).await?;
            let sql = pruning(scope, file_id, cutoff).explained();
            scope.all(sql).await
        })
        .await
    }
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

/// Storage and blob accounting inputs settled at the end of a file-version write.
pub(super) struct VersionAccounting<'a> {
    pub(super) org_id: Option<&'a str>,
    pub(super) added_bytes: i64,
    pub(super) pruned_bytes: i64,
    pub(super) settlement: Option<crate::SettleReservation<'a>>,
}

/// Applies locked blob reference deltas and settles storage accounting in the caller's tx.
pub(super) async fn finish_version_accounting(
    scope: &mut Scope<'_>,
    locked: &[(String, String, i64, i64)],
    blob_deltas: &[(String, Option<String>, i64)],
    accounting: VersionAccounting<'_>,
) -> Result<(), StoreError> {
    if crate::blobs::apply_locked_deltas_in_tx(scope, locked, blob_deltas)
        .await?
        .is_none()
    {
        return Err(StoreError::not_found("blob"));
    }
    if let Some(res) = accounting.settlement {
        crate::storage_quota::settle_in_tx(scope, res.id, accounting.added_bytes, res.cap).await?;
        if accounting.pruned_bytes > 0 {
            crate::storage_quota::adjust_used_bytes_in_tx(
                scope,
                accounting.org_id,
                -accounting.pruned_bytes,
            )
            .await?;
        }
        return Ok(());
    }
    let delta = accounting.added_bytes - accounting.pruned_bytes;
    crate::storage_quota::adjust_used_bytes_in_tx(scope, accounting.org_id, delta).await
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
