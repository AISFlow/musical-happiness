//! WebDAV tree locking and subtree accounting (`LockRank::DavTree` -> `Blob` -> `OrgStorage`).

use std::collections::BTreeSet;

use fvoci_model::{dav::DavNode, new_id};

use crate::dav::{DAV_NODE_COLUMNS, nodes::DeleteDavOutcome};
use crate::db::{Id, LockRank, OptId, RowLock, Scope, Sql, Time};
use crate::error::StoreError;

mod going;

pub(crate) use going::{
    doom_blobs_of_organization_in_tx, forget_member_in_tx, release_subtree_in_tx,
    take_workspace_tree_in_tx,
};

/// The signed reference changes of blobs, as [`crate::blobs::apply_locked_deltas_in_tx`] takes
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
           SELECT org_id, id, parent_id, kind, blob_id, size FROM dav_nodes WHERE id IN (",
    );
    sql.bind_list(root_ids.iter().map(|id| Id(id)));
    if let Some(org) = scope.named_org() {
        sql.push_bind(") AND org_id = ", org);
    } else {
        sql.push(")");
    }
    sql.push(
        " UNION ALL \
             SELECT c.org_id, c.id, c.parent_id, c.kind, c.blob_id, c.size \
             FROM dav_nodes AS c JOIN tree AS t ON c.org_id = t.org_id AND c.parent_id = t.id\
           ) CYCLE id SET in_cycle USING walked ",
    )
    .push(then);
    sql
}

/// A statement over `tree (org_id, id, parent_id, kind, blob_id, size)` containing only live
/// (`deleted_at IS NULL`) nodes at and below `root_ids`.
pub(crate) fn live_subtree_sql(
    scope: &mut Scope<'_>,
    root_ids: &[&str],
    then: &'static str,
) -> Sql {
    let mut sql = scope.sql(
        "WITH RECURSIVE tree AS (\
           SELECT org_id, id, parent_id, kind, blob_id, size FROM dav_nodes \
           WHERE deleted_at IS NULL AND id IN (",
    );
    sql.bind_list(root_ids.iter().map(|id| Id(id)));
    if let Some(org) = scope.named_org() {
        sql.push_bind(") AND org_id = ", org);
    } else {
        sql.push(")");
    }
    sql.push(
        " UNION ALL \
             SELECT c.org_id, c.id, c.parent_id, c.kind, c.blob_id, c.size \
             FROM dav_nodes AS c JOIN tree AS t ON c.org_id = t.org_id AND c.parent_id = t.id \
             WHERE c.deleted_at IS NULL\
           ) CYCLE id SET in_cycle USING walked ",
    )
    .push(then);
    sql
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TreeNodes {
    LiveOnly,
    All,
}

/// The roots of the trees `node_ids` are in, sorted and once each: [`StoreError::NotFound`]
/// if any of them is not there (or is soft-deleted under [`TreeNodes::LiveOnly`]).
async fn roots_of_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
    nodes: TreeNodes,
) -> Result<Vec<String>, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "SELECT n.id, r.id FROM dav_nodes AS n JOIN dav_nodes AS r \
         ON r.org_id = n.org_id AND r.parent_id IS NULL AND r.root_kind = n.root_kind \
         AND (r.owner_id = n.owner_id OR r.workspace_id = n.workspace_id) WHERE n.org_id = ",
    );
    sql.bind(org)
        .push(" AND n.id IN (")
        .bind_list(node_ids.iter().map(|id| Id(id)))
        .push(")");
    if nodes == TreeNodes::LiveOnly {
        sql.push(" AND n.deleted_at IS NULL");
    }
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

/// Holds the roots of the trees that live `node_ids` are in ([`LockRank::DavTree`]), in
/// the order of their identifiers, and returns them.
pub(crate) async fn lock_trees_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
) -> Result<Vec<DavNode>, StoreError> {
    lock_trees_filtered_in_tx(scope, node_ids, TreeNodes::LiveOnly).await
}

/// Holds the roots of the trees that `node_ids` (live or trashed) are in.
pub(crate) async fn lock_trees_any_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
) -> Result<Vec<DavNode>, StoreError> {
    lock_trees_filtered_in_tx(scope, node_ids, TreeNodes::All).await
}

async fn lock_trees_filtered_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
    nodes: TreeNodes,
) -> Result<Vec<DavNode>, StoreError> {
    let roots = roots_of_in_tx(scope, node_ids, nodes).await?;
    let org = scope.org()?;
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE org_id = ",
    ]);
    sql.bind(org.clone())
        .push(" AND id IN (")
        .bind_list(roots.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(
            LockRank::DavTree,
            roots.iter().map(String::as_str),
            RowLock::Update,
        ));
    let locked: Vec<DavNode> = scope.all(sql).await?;
    if locked.len() != roots.len() || roots_of_in_tx(scope, node_ids, nodes).await? != roots {
        return Err(StoreError::not_found("dav_node"));
    }
    let workspaces: Vec<&str> = locked
        .iter()
        .filter_map(|root| root.workspace_id.as_deref())
        .collect();
    if !workspaces.is_empty() {
        let mut sql = scope.sql("SELECT 1 FROM workspaces WHERE org_id = ");
        sql.bind(org)
            .push(" AND deleted_at IS NOT NULL AND id IN (")
            .bind_list(workspaces.iter().map(|id| Id(id)))
            .push(")");
        if scope.exists(sql).await? {
            return Err(StoreError::not_found("workspace"));
        }
    }
    Ok(locked)
}

/// What the subtrees of `root_ids` hold, by blob, in the order of the blobs (those of no
/// blob last); empty if none exist.
pub(crate) async fn held_by_subtrees_in_tx(
    scope: &mut Scope<'_>,
    root_ids: &[&str],
) -> Result<Vec<Held>, StoreError> {
    if root_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = subtree_sql(
        scope,
        root_ids,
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

pub(crate) async fn held_by_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<Vec<Held>, StoreError> {
    held_by_subtrees_in_tx(scope, &[root_id]).await
}

/// What the live (`deleted_at IS NULL`) subtree of `root_id` holds, by blob.
pub(crate) async fn held_by_live_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<Vec<Held>, StoreError> {
    let sql = live_subtree_sql(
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

/// Soft-deletes `root_id` and its live descendants into Trash: sets `deleted_at`,
/// `deleted_by`, and a shared `deletion_id`, removes their `dav_locks`, and keeps
/// `blobs.ref_count` and `org_storage.used_bytes` intact until permanent purge. Their
/// `updated_at`, the modification time clients read, is left as it was.
pub(crate) async fn soft_delete_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
    deleted_by: &str,
) -> Result<DeleteDavOutcome, StoreError> {
    let del_locks = live_subtree_sql(
        scope,
        &[root_id],
        "DELETE FROM dav_locks WHERE (org_id, node_id) IN \
         (SELECT org_id, id FROM tree WHERE NOT in_cycle)",
    );
    scope.execute(del_locks).await?;
    let now = scope.now_millis();
    let deletion_id = new_id();
    let mut upd = live_subtree_sql(scope, &[root_id], "UPDATE dav_nodes SET deleted_at = ");
    upd.bind(Time(now))
        .push_bind(", deleted_by = ", OptId(deleted_by))
        .push_bind(", deletion_id = ", Id(&deletion_id))
        .push(" WHERE deleted_at IS NULL AND (org_id, id) IN (SELECT org_id, id FROM tree WHERE NOT in_cycle)");
    let deleted_nodes = scope.execute(upd).await?;
    if deleted_nodes == 0 {
        return Err(StoreError::not_found("dav_node"));
    }
    Ok(DeleteDavOutcome {
        deleted_nodes,
        freed_bytes: 0,
        zeroed_blob_paths: Vec::new(),
    })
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
         WHERE (b.org_id, b.blob_id) IN (SELECT org_id, blob_id FROM tree WHERE NOT in_cycle) \
         ORDER BY b.blob_id",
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

/// Holds the blobs referenced by the live subtree of `source_id`, which a `COPY` copies.
pub(crate) async fn lock_blobs_for_copy_in_tx(
    scope: &mut Scope<'_>,
    source_id: &str,
    keys: &[&str],
) -> Result<Vec<(String, String, i64, i64)>, StoreError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = live_subtree_sql(
        scope,
        &[source_id],
        "SELECT b.blob_id, b.org_id, b.ref_count, b.size FROM blobs AS b \
         WHERE (b.org_id, b.blob_id) IN (SELECT org_id, blob_id FROM tree WHERE NOT in_cycle) \
         ORDER BY b.blob_id",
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
    let mut sql = scope
        .sql("WITH RECURSIVE up AS (SELECT org_id, id, parent_id FROM dav_nodes WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND id = ", Id(node_id))
        .push(
            " UNION ALL SELECT p.org_id, p.id, p.parent_id FROM dav_nodes AS p \
             JOIN up ON p.org_id = up.org_id AND p.id = up.parent_id\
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
