//! The check a guarded WebDAV write makes in its own transaction, with its trees held:
//! what the request's authorization, conditions and lock checks found before it, found
//! again.

use fvoci_model::dav::{
    DavGuardReach, DavGuardTarget, DavLockRecord, DavNode, DavRefusal, DavWriteGuard,
    first_unsatisfied_lock,
};

use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::locks::{LOCK_COLUMNS, SUBTREE_LOCKS};
use crate::dav::nodes::find_child_in_tx;
use crate::dav::tree;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// The ancestors of `node_id`, from its parent up to its root: none for a root or a
/// node that is not there.
pub(crate) async fn ancestors_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql(
        "WITH RECURSIVE anc AS (SELECT parent_id AS id, 1 AS step FROM dav_nodes \
         WHERE deleted_at IS NULL AND id = ",
    );
    sql.bind(Id(node_id)).push(
        " UNION ALL SELECT n.parent_id, a.step + 1 FROM dav_nodes AS n JOIN anc AS a \
         ON n.id = a.id WHERE n.deleted_at IS NULL) CYCLE id SET in_cycle USING walked \
         SELECT id FROM anc WHERE id IS NOT NULL AND NOT in_cycle ORDER BY step",
    );
    scope.all(sql).await
}

/// Checks `guard` with the trees of its places held: each place still in the tree the
/// request was let write it in, holding the node the write acts on, and as the request's
/// conditions found it; and every lock that holds it satisfied by the guard's tokens,
/// for the account that took it.
///
/// # Errors
///
/// [`StoreError::NotFound`] for a place in another tree now, or whose node is no longer
/// the member there: the request found it where it is no more, as
/// [`tree::lock_trees_in_tx`] answers a node moved before its root was held.
/// [`StoreError::DavRefused`] for a place that changed or that a lock holds against the
/// write, or [`StoreError::Database`].
pub(crate) async fn check_in_tx(
    scope: &mut Scope<'_>,
    guard: &DavWriteGuard<'_>,
) -> Result<(), StoreError> {
    for target in guard.targets {
        let (above, current_id) = place_in_tx(scope, target).await?;
        if target.reach == DavGuardReach::Presence {
            continue;
        }
        let locks = locks_in_tx(scope, target, &above, current_id.as_deref(), guard.now).await?;
        if let Some(node_id) = first_unsatisfied_lock(&locks, guard.tokens, guard.user_id) {
            let node_id = node_id.to_owned();
            return Err(StoreError::DavRefused(DavRefusal::Locked { node_id }));
        }
    }
    Ok(())
}

/// [`check_in_tx`] but for the locks: each place still where, and as, the request found
/// it. A lock taken on a resource made since the request looked asks this alone.
///
/// # Errors
///
/// As [`check_in_tx`].
pub(crate) async fn check_places_in_tx(
    scope: &mut Scope<'_>,
    guard: &DavWriteGuard<'_>,
) -> Result<(), StoreError> {
    for target in guard.targets {
        place_in_tx(scope, target).await?;
    }
    Ok(())
}

/// Checks that `target` is where, and as, its request found it, and returns its parent
/// with the parent's ancestors up to its root, and the node at the place now.
async fn place_in_tx(
    scope: &mut Scope<'_>,
    target: &DavGuardTarget<'_>,
) -> Result<(Vec<String>, Option<String>), StoreError> {
    let mut above: Vec<String> = Vec::new();
    if let Some(parent_id) = target.parent_id {
        above.push(parent_id.to_owned());
        above.extend(ancestors_in_tx(scope, parent_id).await?);
    }
    let root = above.last().map(String::as_str).or(target.node_id);
    let current = current_in_tx(scope, target).await?;
    let current_id = current.as_ref().map(|node| node.id.as_str());
    let moved = target
        .node_id
        .is_some_and(|node_id| current_id != Some(node_id));
    if root != Some(target.root_id) || moved {
        return Err(StoreError::not_found("dav_node"));
    }
    if let Some(seen) = target.seen_etag
        && current.as_ref().map(|node| node.etag.as_str()) != seen
    {
        return Err(StoreError::DavRefused(DavRefusal::PreconditionFailed));
    }
    Ok((above, current.map(|node| node.id)))
}

/// What is at the place now: the member of its parent by its name, or the root.
async fn current_in_tx(
    scope: &mut Scope<'_>,
    target: &DavGuardTarget<'_>,
) -> Result<Option<DavNode>, StoreError> {
    match (target.parent_id, target.node_id) {
        (Some(parent_id), _) => find_child_in_tx(scope, parent_id, target.name).await,
        (None, Some(node_id)) => node_in_tx(scope, node_id).await,
        (None, None) => Ok(None),
    }
}

/// The node `node_id`, if it is there.
pub(crate) async fn node_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
) -> Result<Option<DavNode>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE deleted_at IS NULL AND id = ",
    ]);
    sql.bind(Id(node_id));
    scope.first(sql).await
}

/// The unexpired locks that hold the place: on its node, `Depth: infinity` on its
/// parent and the parent's ancestors (`above`), on the parent itself when the write
/// changes its members, and below the node for [`DavGuardReach::Subtree`].
async fn locks_in_tx(
    scope: &mut Scope<'_>,
    target: &DavGuardTarget<'_>,
    above: &[String],
    current_id: Option<&str>,
    now: i64,
) -> Result<Vec<DavLockRecord>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        LOCK_COLUMNS,
        " FROM dav_locks WHERE expires_at > ",
    ]);
    sql.bind(Time(now)).push(" AND (false");
    if let Some(node_id) = current_id {
        sql.push_bind(" OR node_id = ", Id(node_id));
    }
    if !above.is_empty() {
        sql.push(" OR (depth = 'infinity' AND node_id IN (")
            .bind_list(above.iter().map(|id| Id(id)))
            .push("))");
    }
    // A write to a free place adds a member, whatever the request said.
    if let (true, Some(parent_id)) = (target.membership || current_id.is_none(), target.parent_id) {
        sql.push_bind(" OR node_id = ", Id(parent_id));
    }
    sql.push(")");
    let mut locks: Vec<DavLockRecord> = scope.all(sql).await?;
    if let (DavGuardReach::Subtree, Some(node_id)) = (target.reach, current_id) {
        let mut below = tree::subtree_sql(scope, &[node_id], SUBTREE_LOCKS);
        below.bind(Time(now));
        let below: Vec<DavLockRecord> = scope.all(below).await?;
        locks.extend(below);
    }
    Ok(locks)
}
