//! Trees and blobs that go for good: subtrees released with their blobs and bytes, and what
//! of them goes with a member, a workspace or an organization.

use super::{
    BlobDeltas, dropping, held_by_subtree_in_tx, held_by_subtrees_in_tx, lock_blobs_of_trees_in_tx,
    lock_trees_any_in_tx, node_count,
};
use crate::dav::nodes::DeleteDavOutcome;
use crate::db::{Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::{blobs, loose_objects, storage_quota};

/// Deletes `root_ids` and everything under them in one lock-rank-ordered pass
/// (`Blob` then `OrgStorage`), releasing all blob references and organization bytes.
async fn release_subtrees_in_tx(
    scope: &mut Scope<'_>,
    root_ids: &[&str],
) -> Result<DeleteDavOutcome, StoreError> {
    if root_ids.is_empty() {
        return Ok(DeleteDavOutcome {
            deleted_nodes: 0,
            freed_bytes: 0,
            zeroed_blob_paths: Vec::new(),
        });
    }
    let held = held_by_subtrees_in_tx(scope, root_ids).await?;
    if held.is_empty() {
        return Err(StoreError::not_found("dav_node"));
    }
    let keys: Vec<&str> = held.iter().filter_map(|h| h.blob_id.as_deref()).collect();
    let locked = lock_blobs_of_trees_in_tx(scope, root_ids, &keys).await?;
    let mut del = scope.sql("DELETE FROM dav_nodes WHERE org_id = ");
    del.bind(scope.org()?)
        .push(" AND id IN (")
        .bind_list(root_ids.iter().map(|id| Id(id)))
        .push(")");
    scope.execute(del).await?;
    let (deltas, freed_bytes) = dropping(&held);
    let zeroed_blob_paths = blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .unwrap_or_default();
    if freed_bytes > 0 {
        storage_quota::adjust_used_bytes_in_tx(scope, None, -freed_bytes).await?;
    }
    Ok(DeleteDavOutcome {
        deleted_nodes: u64::try_from(node_count(&held)).unwrap_or(0),
        freed_bytes,
        zeroed_blob_paths,
    })
}

pub(crate) async fn release_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<DeleteDavOutcome, StoreError> {
    release_subtrees_in_tx(scope, &[root_id]).await
}

/// Removes a member's WebDAV tokens, locks, library items, and personal tree on leaving
/// or account erasure, returning blob paths whose `ref_count` reached `0`.
pub(crate) async fn forget_member_in_tx(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<Vec<String>, StoreError> {
    for delete in [
        "DELETE FROM dav_tokens WHERE user_id = ",
        "DELETE FROM dav_locks WHERE owner_user_id = ",
        "DELETE FROM library_items WHERE owner_id = ",
        "DELETE FROM library_sync_cursors WHERE owner_id = ",
    ] {
        let mut sql = scope.sql(delete);
        sql.bind(Id(user_id))
            .push_bind(" AND org_id = ", scope.org()?);
        scope.execute(sql).await?;
    }
    let mut sql = scope.sql("SELECT id FROM dav_nodes WHERE org_id = ");
    sql.bind(scope.org()?)
        .push(" AND parent_id IS NULL AND root_kind = 'personal' AND owner_id = ")
        .bind(Id(user_id));
    let Some(root_id): Option<String> = scope.first(sql).await? else {
        return Ok(Vec::new());
    };
    lock_trees_any_in_tx(scope, &[&root_id]).await?;
    let outcome = release_subtree_in_tx(scope, &root_id).await?;
    Ok(outcome.zeroed_blob_paths)
}

/// Deletes the tree of a workspace going for good under its root lock, returning
/// blob deltas and logical bytes for the caller's single pass.
pub(crate) async fn take_workspace_tree_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(BlobDeltas, i64), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("SELECT id FROM dav_nodes WHERE org_id = ");
    sql.bind(org.clone())
        .push(" AND parent_id IS NULL AND root_kind = 'workspace' AND workspace_id = ")
        .bind(Id(workspace_id));
    let Some(root_id): Option<String> = scope.first(sql).await? else {
        return Ok((Vec::new(), 0));
    };
    let mut lock = scope.sql("SELECT id FROM dav_nodes WHERE org_id = ");
    lock.bind(org.clone()).push_bind(" AND id = ", Id(&root_id));
    scope
        .hold(LockRank::DavTree, &root_id, lock, RowLock::Update)
        .await?;
    let held = held_by_subtree_in_tx(scope, &root_id).await?;
    let mut del = scope.sql("DELETE FROM dav_nodes WHERE org_id = ");
    del.bind(org).push_bind(" AND id = ", Id(&root_id));
    scope.execute(del).await?;
    Ok(dropping(&held))
}

/// Dooms every non-empty blob in the scope's organization as the organization goes,
/// returning their object paths for immediate post-commit storage deletion.
pub(crate) async fn doom_blobs_of_organization_in_tx(
    scope: &mut Scope<'_>,
) -> Result<Vec<String>, StoreError> {
    let sql = scope.sql("SELECT blob_id, org_id FROM blobs WHERE size > 0 ORDER BY blob_id");
    let names_org = loose_objects::org_column(scope).is_some();
    let mut doomed = Vec::new();
    let mut paths = Vec::new();
    for row in scope.fetch_all(sql).await? {
        let org = if names_org { Some(row.id(1)?) } else { None };
        let path = fvoci_model::BlobKey::for_id(&row.id(0)?);
        paths.push(path.clone());
        doomed.push((path, org));
    }
    loose_objects::doom(scope, &doomed).await?;
    Ok(paths)
}
