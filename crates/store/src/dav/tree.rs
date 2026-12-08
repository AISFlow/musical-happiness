//! The lock of a WebDAV tree, and what a subtree holds and lets go of.
//!
//! A tree is a root collection (a member's personal root or a workspace's root) and
//! everything under it. Every change of a tree holds the root's row first
//! ([`LockRank::DavTree`]), the roots of two trees in the order of their identifiers, and
//! reads the tree after that: as the change before it left it. Two `MOVE`s that cross
//! wait for each other, and the second finds the cycle; nothing is put into a collection
//! that a `DELETE` is taking away, so nothing is cascaded away unreleased. Under the lock
//! a subtree is walked by the database ([`subtree_sql`]) and never bound node by node, so
//! a collection of any size is deleted or moved in a fixed number of statements.

use std::collections::BTreeSet;

use fvoci_model::dav::DavNode;

use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::DeleteDavOutcome;
use crate::db::{Id, LockRank, RowLock, Scope, Sql};
use crate::error::StoreError;
use crate::loose_objects;
use crate::storage_quota;

/// The signed reference changes of blobs, as [`blobs::apply_locked_deltas_in_tx`] takes
/// them: `(blob_id, org_id, delta)`.
pub(crate) type BlobDeltas = Vec<(String, Option<String>, i64)>;

/// What the nodes of a subtree hold of one blob, or of none (collections).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    /// The blob, or `None` for the nodes that name none.
    pub(crate) blob_id: Option<String>,
    /// How many nodes name it.
    pub(crate) nodes: i64,
    /// The logical bytes of those nodes.
    pub(crate) bytes: i64,
}

/// A statement over `tree (id, parent_id, kind, blob_id, size)`: the nodes `root_ids`
/// and every node under them, followed by `then`, which reads it `WHERE NOT in_cycle`.
/// A row that would close a cycle is marked `in_cycle` and not walked past, so a cycle,
/// which the lock of the tree keeps from being made, never walks forever.
pub(crate) fn subtree_sql(scope: &mut Scope<'_>, root_ids: &[&str], then: &'static str) -> Sql {
    let mut sql = scope.sql(
        "WITH RECURSIVE tree AS (\
           SELECT id, parent_id, kind, blob_id, size FROM dav_nodes WHERE id IN (",
    );
    sql.bind_list(root_ids.iter().map(|id| Id(id)))
        .push(
            ") UNION ALL \
             SELECT c.id, c.parent_id, c.kind, c.blob_id, c.size \
             FROM dav_nodes AS c JOIN tree AS t ON c.parent_id = t.id\
           ) CYCLE id SET in_cycle USING walked ",
        )
        .push(then);
    sql
}

/// The roots of the trees `node_ids` are in, sorted and once each: [`StoreError::NotFound`]
/// if any of them is not there.
async fn roots_of_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql(
        "SELECT n.id, r.id FROM dav_nodes AS n JOIN dav_nodes AS r \
         ON r.org_id = n.org_id AND r.parent_id IS NULL AND r.root_kind = n.root_kind \
         AND (r.owner_id = n.owner_id OR r.workspace_id = n.workspace_id) WHERE n.id IN (",
    );
    sql.bind_list(node_ids.iter().map(|id| Id(id))).push(")");
    let mut found = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for row in scope.fetch_all(sql).await? {
        found.insert(row.id(0)?);
        roots.insert(row.id(1)?);
    }
    let asked: BTreeSet<&str> = node_ids.iter().copied().collect();
    if found.len() != asked.len() {
        return Err(StoreError::not_found("dav_node"));
    }
    Ok(roots.into_iter().collect())
}

/// Holds the roots of the trees that `node_ids` are in ([`LockRank::DavTree`]), in the
/// order of their identifiers, and returns them: from here to the end of the transaction
/// no other change of those trees runs.
///
/// # Errors
///
/// [`StoreError::NotFound`] for a node that is gone, or that moved into another tree
/// before its root was held (the request found it where it is no more), and for a
/// workspace in the trash, whose tree takes no change.
pub(crate) async fn lock_trees_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
) -> Result<Vec<DavNode>, StoreError> {
    let roots = roots_of_in_tx(scope, node_ids).await?;
    let mut sql = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id IN ("]);
    sql.bind_list(roots.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(
            LockRank::DavTree,
            roots.iter().map(String::as_str),
            RowLock::Update,
        ));
    let locked: Vec<DavNode> = scope.all(sql).await?;
    if locked.len() != roots.len() || roots_of_in_tx(scope, node_ids).await? != roots {
        return Err(StoreError::not_found("dav_node"));
    }
    let workspaces: Vec<&str> = locked
        .iter()
        .filter_map(|root| root.workspace_id.as_deref())
        .collect();
    if !workspaces.is_empty() {
        let mut sql =
            scope.sql("SELECT 1 FROM workspaces WHERE deleted_at IS NOT NULL AND id IN (");
        sql.bind_list(workspaces.iter().map(|id| Id(id))).push(")");
        if scope.exists(sql).await? {
            return Err(StoreError::not_found("workspace"));
        }
    }
    Ok(locked)
}

/// What the subtree of `root_id` holds, by blob, in the order of the blobs (those of no
/// blob last); empty if there is no such node.
pub(crate) async fn held_by_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<Vec<Held>, StoreError> {
    let sql = subtree_sql(
        scope,
        &[root_id],
        "SELECT blob_id, count(*)::bigint, COALESCE(sum(size), 0)::bigint FROM tree \
         WHERE NOT in_cycle GROUP BY blob_id ORDER BY blob_id",
    );
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            Ok(Held {
                blob_id: row.opt_id(0)?,
                nodes: row.int(1)?,
                bytes: row.int(2)?,
            })
        })
        .collect()
}

/// Holds the blobs that the subtrees of `root_ids` name ([`LockRank::Blob`]), in one
/// statement whatever their number. `keys` are those blobs' identifiers, sorted, as read
/// under the trees' lock: the statement takes no other.
pub(crate) async fn lock_blobs_of_trees_in_tx(
    scope: &mut Scope<'_>,
    root_ids: &[&str],
    keys: &[&str],
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = subtree_sql(
        scope,
        root_ids,
        "SELECT b.blob_id, b.org_id, b.ref_count, b.size FROM blobs AS b \
         WHERE b.blob_id IN (SELECT blob_id FROM tree WHERE NOT in_cycle) ORDER BY b.blob_id",
    );
    sql.push_lock(scope.rows_lock(
        LockRank::Blob,
        keys.iter().copied(),
        RowLock::Update.of("b"),
    ));
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.id(0)?, row.id(1)?, row.int(2)?, row.int(3)?)))
        .collect()
}

/// The logical bytes of the nodes `held` counts.
pub(crate) fn byte_count(held: &[Held]) -> i64 {
    held.iter()
        .map(|h| h.bytes)
        .fold(0_i64, i64::saturating_add)
}

/// How many nodes `held` counts.
pub(crate) fn node_count(held: &[Held]) -> i64 {
    held.iter()
        .map(|h| h.nodes)
        .fold(0_i64, i64::saturating_add)
}

/// Whether `node_id` is `ancestor_id` or under it, walking up from the node: as many
/// steps as the node is deep.
pub(crate) async fn is_within_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    ancestor_id: &str,
) -> Result<bool, StoreError> {
    let mut sql =
        scope.sql("WITH RECURSIVE up AS (SELECT id, parent_id FROM dav_nodes WHERE id = ");
    sql.bind(Id(node_id))
        .push(
            " UNION ALL SELECT p.id, p.parent_id FROM dav_nodes AS p JOIN up ON p.id = up.parent_id\
             ) CYCLE id SET in_cycle USING walked SELECT 1 FROM up WHERE id = ",
        )
        .bind(Id(ancestor_id));
    scope.exists(sql).await
}

/// The reference changes that dropping `held` makes, and the bytes it frees.
pub(crate) fn dropping(held: &[Held]) -> (BlobDeltas, i64) {
    let deltas = held
        .iter()
        .filter_map(|h| Some((h.blob_id.clone()?, None, -h.nodes)))
        .collect();
    (deltas, byte_count(held))
}

/// Deletes `root_id` and everything under it (their properties, locks and the links of
/// library items go with them) and lets go of what they held: each blob loses the
/// references of the nodes that named it (one that has none left is doomed, as
/// [`blobs`] has it) and the organization gets their bytes back. The caller holds the
/// tree ([`lock_trees_in_tx`]).
///
/// # Errors
///
/// [`StoreError::NotFound`] if there is no such node, or the database's error.
pub(crate) async fn release_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<DeleteDavOutcome, StoreError> {
    let held = held_by_subtree_in_tx(scope, root_id).await?;
    if held.is_empty() {
        return Err(StoreError::not_found("dav_node"));
    }
    let keys: Vec<&str> = held.iter().filter_map(|h| h.blob_id.as_deref()).collect();
    let locked = lock_blobs_of_trees_in_tx(scope, &[root_id], &keys).await?;
    let mut del = scope.sql("DELETE FROM dav_nodes WHERE id = ");
    del.bind(Id(root_id));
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

/// Removes what a member has of WebDAV in the scope's organization, once they leave it
/// or their account is erased: their device tokens, their locks anywhere in it, their
/// library items, and their personal tree with its files, released as a `DELETE`
/// releases them. Nothing of it stays for nobody to reach: the account's row is kept,
/// so its references would never cascade. Taken last: the caller holds nothing at a
/// rank past [`LockRank::DavTree`].
///
/// # Errors
///
/// The database's error.
pub(crate) async fn forget_member_in_tx(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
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
    let mut sql = scope.sql(
        "SELECT id FROM dav_nodes WHERE parent_id IS NULL AND root_kind = 'personal' \
         AND owner_id = ",
    );
    sql.bind(Id(user_id));
    let Some(root_id): Option<String> = scope.first(sql).await? else {
        return Ok(());
    };
    lock_trees_in_tx(scope, &[&root_id]).await?;
    release_subtree_in_tx(scope, &root_id).await?;
    Ok(())
}

/// Deletes the tree of a workspace that goes for good, under its root's lock, and
/// returns the reference changes and the bytes its nodes held, for the caller's one
/// pass over the blobs of everything the workspace leaves (`trash::remove_containers`).
///
/// # Errors
///
/// The database's error.
pub(crate) async fn take_workspace_tree_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(BlobDeltas, i64), StoreError> {
    let mut sql = scope.sql(
        "SELECT id FROM dav_nodes WHERE parent_id IS NULL AND root_kind = 'workspace' \
         AND workspace_id = ",
    );
    sql.bind(Id(workspace_id));
    let Some(root_id): Option<String> = scope.first(sql).await? else {
        return Ok((Vec::new(), 0));
    };
    let mut lock = scope.sql("SELECT id FROM dav_nodes WHERE id = ");
    lock.bind(Id(&root_id));
    scope
        .hold(LockRank::DavTree, &root_id, lock, RowLock::Update)
        .await?;
    let held = held_by_subtree_in_tx(scope, &root_id).await?;
    let mut del = scope.sql("DELETE FROM dav_nodes WHERE id = ");
    del.bind(Id(&root_id));
    scope.execute(del).await?;
    Ok(dropping(&held))
}

/// Dooms the object of every blob the scope's organization still has, as the
/// organization goes with its rows: what its members' personal trees held, which no
/// workspace's removal let go of. The organization's row is held, so no blob is added.
///
/// # Errors
///
/// The database's error.
pub(crate) async fn doom_blobs_of_organization_in_tx(
    scope: &mut Scope<'_>,
) -> Result<(), StoreError> {
    let sql = scope.sql("SELECT blob_id, org_id FROM blobs WHERE size > 0 ORDER BY blob_id");
    let names_org = loose_objects::org_column(scope).is_some();
    let mut doomed = Vec::new();
    for row in scope.fetch_all(sql).await? {
        let org = if names_org { Some(row.id(1)?) } else { None };
        doomed.push((fvoci_model::BlobKey::for_id(&row.id(0)?), org));
    }
    loose_objects::doom(scope, &doomed).await
}
