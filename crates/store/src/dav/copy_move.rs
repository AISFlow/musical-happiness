//! WebDAV `COPY` and `MOVE` of a subtree, metadata alone: no object in storage is copied,
//! the blobs of a copy gain references, and the organization's bytes grow by it. A
//! destination that is replaced (`Overwrite: T`) is deleted as `DELETE` deletes, into the
//! Trash, where it keeps its references and bytes until it is purged (RFC 4918 §9.8.4,
//! §9.9.3). Both trees are held first (`tree`), and each subtree is read, copied, moved
//! or trashed by statements whose number does not grow with its size.

use std::collections::BTreeSet;

use fvoci_model::dav::{DavNode, DavNodeKind, DavWriteGuard, is_finder_metadata_chatter};
use fvoci_model::new_id;

use crate::Store;
use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::guard;
use crate::dav::nodes::find_child_in_tx;
use crate::dav::tree::{self, Held};
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::storage_quota;

/// Most nodes one `COPY` makes: each takes an identifier made here, and all of them go
/// to the database in one statement.
pub const DAV_MAX_COPIED_NODES: i64 = 100_000;

/// Parameters for an atomic O(1) metadata `COPY` transaction.
#[derive(Debug, Clone, Copy)]
pub struct CopyDavParams<'a> {
    /// Source node UUID.
    pub source_id: &'a str,
    /// Destination parent collection UUID.
    pub dest_parent_id: &'a str,
    /// Destination canonical NFC segment name.
    pub dest_name: &'a str,
    /// Actor user UUID.
    pub actor_id: &'a str,
    /// `true` for `Depth: 0` (collection copies only itself + properties, no members).
    pub depth_zero: bool,
    /// `true` for `Overwrite: T`, `false` for `Overwrite: F` (412 if destination exists).
    pub overwrite: bool,
    /// Effective organization logical storage ceiling in bytes.
    pub storage_cap: i64,
    /// What the request's checks found, checked again with both trees held.
    pub guard: DavWriteGuard<'a>,
}

/// Parameters for an atomic O(1) metadata `MOVE` transaction.
#[derive(Debug, Clone, Copy)]
pub struct MoveDavParams<'a> {
    /// Source node UUID.
    pub source_id: &'a str,
    /// Destination parent collection UUID.
    pub dest_parent_id: &'a str,
    /// Destination canonical NFC segment name.
    pub dest_name: &'a str,
    /// `true` for `Overwrite: T`, `false` for `Overwrite: F`.
    pub overwrite: bool,
    /// Actor user UUID, who deleted a replaced destination.
    pub actor_id: &'a str,
    /// What the request's checks found, checked again with both trees held.
    pub guard: DavWriteGuard<'a>,
}

/// Outcome of `COPY` or `MOVE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyMoveOutcome {
    /// Completed: `created = true` -> HTTP 201, `created = false` (replaced existing) -> HTTP 204.
    Done {
        /// Resulting node at destination.
        node: Box<DavNode>,
        /// Whether a new destination resource was created (`true`) or an existing one replaced (`false`).
        created: bool,
    },
    /// Destination already existed and `Overwrite: F` was requested -> HTTP 412.
    PreconditionFailed,
    /// Source and destination conflict (e.g. moving/copying a collection into itself or descendant) -> HTTP 403.
    Forbidden(&'static str),
}

struct PreparedTransfer {
    source: DavNode,
    dest_parent: DavNode,
    existing_dest: Option<DavNode>,
}

enum TransferMode {
    Copy,
    Move,
}

struct TransferSpec<'a> {
    source_id: &'a str,
    dest_parent_id: &'a str,
    dest_name: &'a str,
    overwrite: bool,
    mode: TransferMode,
    guard: DavWriteGuard<'a>,
}

enum TransferPlan {
    Ready(Box<PreparedTransfer>),
    Early(CopyMoveOutcome),
}

/// Holds the trees of the source and of the destination, then reads both as the change
/// before this one left them: a `MOVE` that crossed this one is done, or waits.
async fn prepare_transfer_in_tx(
    scope: &mut Scope<'_>,
    spec: TransferSpec<'_>,
) -> Result<TransferPlan, StoreError> {
    tree::lock_trees_in_tx(scope, &[spec.source_id, spec.dest_parent_id]).await?;
    guard::check_in_tx(scope, &spec.guard).await?;
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE deleted_at IS NULL AND id IN (",
    ]);
    sql.bind(Id(spec.source_id))
        .push_bind(", ", Id(spec.dest_parent_id))
        .push(")");
    let nodes: Vec<DavNode> = scope.all(sql).await?;
    let found = |id: &str| nodes.iter().find(|n| n.id == id).cloned();
    let source = found(spec.source_id).ok_or_else(|| StoreError::not_found("dav_source"))?;
    let dest_parent =
        found(spec.dest_parent_id).ok_or_else(|| StoreError::not_found("dav_dest_parent"))?;
    if matches!(spec.mode, TransferMode::Move) && source.parent_id.is_none() {
        return Ok(early("cannot move WebDAV root"));
    }
    if dest_parent.kind != DavNodeKind::Collection {
        return Err(StoreError::InvalidInput(
            "destination parent is not a collection",
        ));
    }
    if tree::is_within_in_tx(scope, spec.dest_parent_id, spec.source_id).await? {
        return Ok(early(
            "cannot copy or move a collection into itself or a descendant",
        ));
    }
    let existing_dest = find_child_in_tx(scope, spec.dest_parent_id, spec.dest_name).await?;
    if let Some(ref dest) = existing_dest {
        if dest.id == spec.source_id {
            return Ok(early("source and destination are the same resource"));
        }
        if !spec.overwrite {
            return Ok(TransferPlan::Early(CopyMoveOutcome::PreconditionFailed));
        }
        // Replacing the destination would delete the source with it.
        if tree::is_within_in_tx(scope, spec.source_id, &dest.id).await? {
            return Ok(early("cannot replace a collection that holds the source"));
        }
    }
    Ok(TransferPlan::Ready(Box::new(PreparedTransfer {
        source,
        dest_parent,
        existing_dest,
    })))
}

fn early(reason: &'static str) -> TransferPlan {
    TransferPlan::Early(CopyMoveOutcome::Forbidden(reason))
}

/// Inserts the copy of the plan's source (of it alone for `depth_zero`) under its
/// destination parent as `dest_name`, with the dead properties of each node, in one
/// statement: `fresh` holds as many new identifiers as the copy has nodes, given out in
/// the order of the source nodes' identifiers.
async fn insert_copy_in_tx(
    scope: &mut Scope<'_>,
    plan: &PreparedTransfer,
    params: &CopyDavParams<'_>,
    fresh: &[String],
) -> Result<(), StoreError> {
    let CopyDavParams {
        depth_zero,
        dest_name,
        actor_id,
        ..
    } = *params;
    let (now, source, dest) = (scope.now_millis(), &plan.source, &plan.dest_parent);
    let mut sql = tree::live_subtree_sql(
        scope,
        &[&source.id],
        ", src AS (SELECT id, row_number() OVER (ORDER BY id) AS n FROM tree \
           WHERE NOT in_cycle AND (id = ",
    );
    sql.bind(Id(&source.id))
        .push_bind(" OR NOT ", depth_zero)
        .push_bind(
            ")), fresh AS (SELECT value::uuid AS id, ordinality AS n \
             FROM jsonb_array_elements_text(",
            Param::jsonb(&fresh)?,
        )
        .push(
            ") WITH ORDINALITY), map AS (SELECT src.id AS old_id, fresh.id AS new_id \
             FROM src JOIN fresh USING (n)), made AS (INSERT INTO dav_nodes \
             (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, size, \
              etag, content_type, display_name, is_metadata_hidden, created_by, created_at, \
              updated_at) SELECT m.new_id, ",
        )
        .bind(dest.root_kind.as_str())
        .push_bind(", ", OptId(dest.owner_id.as_deref().unwrap_or_default()))
        .push_bind(
            ", ",
            OptId(dest.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", COALESCE(pm.new_id, ", Id(&dest.id))
        .push_bind("), CASE WHEN n.id = ", Id(&source.id))
        .push_bind(" THEN ", dest_name)
        .push(
            " ELSE n.name END, n.kind, n.blob_id, n.size, m.new_id::text, n.content_type, \
             n.display_name, CASE WHEN n.id = ",
        )
        .bind(Id(&source.id))
        .push_bind(" THEN ", is_finder_metadata_chatter(dest_name))
        .push_bind(" ELSE n.is_metadata_hidden END, ", OptId(actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(
            " FROM map AS m JOIN dav_nodes AS n ON n.id = m.old_id \
             LEFT JOIN map AS pm ON pm.old_id = n.parent_id RETURNING id, is_metadata_hidden), \
             copied_pages AS (INSERT INTO library_pages \
             (dav_node_id, page_number, content_text, search_vector, analyzer_version, \
              source_etag, updated_at) \
             SELECT m.new_id, lp.page_number, lp.content_text, lp.search_vector, \
              lp.analyzer_version, m.new_id::text, ",
        )
        .bind(Time(now))
        .push(
            " FROM map AS m JOIN library_pages AS lp ON lp.dav_node_id = m.old_id \
             JOIN made ON made.id = m.new_id WHERE NOT made.is_metadata_hidden) \
             INSERT INTO dav_props (node_id, namespace, local_name, value_xml, updated_at) \
             SELECT m.new_id, p.namespace, p.local_name, p.value_xml, ",
        )
        .bind(Time(now))
        .push(" FROM map AS m JOIN dav_props AS p ON p.node_id = m.old_id");
    scope.execute(sql).await?;
    Ok(())
}

/// The node at `(parent_id, name)`, which the transaction has just written.
async fn written_in_tx(
    scope: &mut Scope<'_>,
    parent_id: &str,
    name: &str,
) -> Result<DavNode, StoreError> {
    find_child_in_tx(scope, parent_id, name)
        .await?
        .ok_or(StoreError::NoRows)
}

/// Moves `source` under `dest_parent` as `dest_name`: its locks and those under it are
/// dropped (RFC 4918 §7.5: a lock is not moved with its resource), and the whole subtree
/// becomes the destination tree's if that is another.
async fn rebind_moved_in_tx(
    scope: &mut Scope<'_>,
    source: &DavNode,
    dest_parent: &DavNode,
    dest_name: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let sql = tree::live_subtree_sql(
        scope,
        &[&source.id],
        "DELETE FROM dav_locks WHERE node_id IN (SELECT id FROM tree WHERE NOT in_cycle)",
    );
    scope.execute(sql).await?;
    let owner = OptId(dest_parent.owner_id.as_deref().unwrap_or_default());
    let workspace = OptId(dest_parent.workspace_id.as_deref().unwrap_or_default());
    if source.root_kind != dest_parent.root_kind
        || source.owner_id != dest_parent.owner_id
        || source.workspace_id != dest_parent.workspace_id
    {
        // Keep any already-trashed descendants anchored under the source root so
        // moving a folder across personal/workspace roots never leaks trashed items.
        let mut root_sql =
            scope.sql("SELECT id FROM dav_nodes WHERE parent_id IS NULL AND root_kind = ");
        root_sql.bind(source.root_kind.as_str());
        if let Some(ref owner_id) = source.owner_id {
            root_sql.push_bind(" AND owner_id = ", Id(owner_id));
        } else if let Some(ref workspace_id) = source.workspace_id {
            root_sql.push_bind(" AND workspace_id = ", Id(workspace_id));
        }
        if let Some(old_root_id) = scope.first::<String>(root_sql).await? {
            let mut detach =
                tree::live_subtree_sql(scope, &[&source.id], "UPDATE dav_nodes SET parent_id = ");
            detach
                .bind(Id(&old_root_id))
                .push_bind(", updated_at = ", Time(now))
                .push(
                    " WHERE deleted_at IS NOT NULL \
                      AND parent_id IN (SELECT id FROM tree WHERE NOT in_cycle)",
                );
            scope.execute(detach).await?;
        }
        let mut sql =
            tree::live_subtree_sql(scope, &[&source.id], "UPDATE dav_nodes SET root_kind = ");
        sql.bind(dest_parent.root_kind.as_str())
            .push_bind(", owner_id = ", owner)
            .push_bind(", workspace_id = ", workspace)
            .push(" WHERE id IN (SELECT id FROM tree WHERE NOT in_cycle)");
        scope.execute(sql).await?;
    }
    let new_etag = new_id();
    let mut upd = scope.sql("UPDATE dav_nodes SET parent_id = ");
    upd.bind(Id(&dest_parent.id))
        .push_bind(", name = ", dest_name)
        .push_bind(
            ", is_metadata_hidden = ",
            is_finder_metadata_chatter(dest_name),
        )
        .push_bind(", etag = ", &new_etag)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE id = ", Id(&source.id));
    scope.execute(upd).await?;
    crate::paper::jobs::on_dav_moved_in_tx(scope, source, dest_name, &new_etag).await?;
    Ok(())
}

/// What a copy of `source` holds: of the node alone for a `Depth: 0` copy of a
/// collection, of its live subtree otherwise.
async fn held_by_copy_in_tx(
    scope: &mut Scope<'_>,
    source: &DavNode,
    params: &CopyDavParams<'_>,
) -> Result<Vec<Held>, StoreError> {
    if params.depth_zero && source.kind == DavNodeKind::Collection {
        return Ok(vec![Held {
            blob_id: None,
            nodes: 1,
            bytes: 0,
        }]);
    }
    tree::held_by_live_subtree_in_tx(scope, &source.id).await
}

/// Changes the organization's bytes by `net`: a growth is counted against `cap` as an
/// upload is, a shrink is given back.
async fn settle_net_bytes_in_tx(
    scope: &mut Scope<'_>,
    net: i64,
    cap: i64,
) -> Result<(), StoreError> {
    if net > 0 {
        let expires = scope.now_millis().saturating_add(60_000);
        let res = storage_quota::reserve_in_tx(scope, net, cap, expires).await?;
        storage_quota::settle_in_tx(scope, &res.id, net, cap).await?;
    } else if net < 0 {
        storage_quota::adjust_used_bytes_in_tx(scope, None, net).await?;
    }
    Ok(())
}

async fn copy_in_tx(
    scope: &mut Scope<'_>,
    params: CopyDavParams<'_>,
) -> Result<CopyMoveOutcome, StoreError> {
    let spec = TransferSpec {
        source_id: params.source_id,
        dest_parent_id: params.dest_parent_id,
        dest_name: params.dest_name,
        overwrite: params.overwrite,
        mode: TransferMode::Copy,
        guard: params.guard,
    };
    let plan = match prepare_transfer_in_tx(scope, spec).await? {
        TransferPlan::Ready(plan) => *plan,
        TransferPlan::Early(outcome) => return Ok(outcome),
    };
    let added = held_by_copy_in_tx(scope, &plan.source, &params).await?;
    let copied = tree::node_count(&added);
    if copied > DAV_MAX_COPIED_NODES {
        return Ok(CopyMoveOutcome::Forbidden(
            "too many members to copy at once",
        ));
    }
    if let Some(dest) = &plan.existing_dest {
        tree::soft_delete_subtree_in_tx(scope, &dest.id, params.actor_id).await?;
    }
    // The blobs of the copy, held in one pass in the order of their identifiers.
    let keys: BTreeSet<&str> = added.iter().filter_map(|h| h.blob_id.as_deref()).collect();
    let keys: Vec<&str> = keys.into_iter().collect();
    let locked = tree::lock_blobs_for_copy_in_tx(scope, &plan.source.id, &keys).await?;
    let deltas: Vec<_> = added
        .iter()
        .filter_map(|h| Some((h.blob_id.clone()?, None, h.nodes)))
        .collect();
    let fresh: Vec<String> = (0..copied).map(|_| new_id()).collect();
    insert_copy_in_tx(scope, &plan, &params, &fresh).await?;
    blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .ok_or_else(|| StoreError::not_found("blob"))?;
    settle_net_bytes_in_tx(scope, tree::byte_count(&added), params.storage_cap).await?;
    let node = written_in_tx(scope, params.dest_parent_id, params.dest_name).await?;
    crate::paper::jobs::on_dav_copied_in_tx(scope, &node.id).await?;
    Ok(CopyMoveOutcome::Done {
        node: Box::new(node),
        created: plan.existing_dest.is_none(),
    })
}

async fn move_in_tx(
    scope: &mut Scope<'_>,
    params: MoveDavParams<'_>,
) -> Result<CopyMoveOutcome, StoreError> {
    let spec = TransferSpec {
        source_id: params.source_id,
        dest_parent_id: params.dest_parent_id,
        dest_name: params.dest_name,
        overwrite: params.overwrite,
        mode: TransferMode::Move,
        guard: params.guard,
    };
    let plan = match prepare_transfer_in_tx(scope, spec).await? {
        TransferPlan::Ready(plan) => *plan,
        TransferPlan::Early(outcome) => return Ok(outcome),
    };
    if let Some(dest) = &plan.existing_dest {
        tree::soft_delete_subtree_in_tx(scope, &dest.id, params.actor_id).await?;
    }
    rebind_moved_in_tx(scope, &plan.source, &plan.dest_parent, params.dest_name).await?;
    let node = written_in_tx(scope, params.dest_parent_id, params.dest_name).await?;
    Ok(CopyMoveOutcome::Done {
        node: Box::new(node),
        created: plan.existing_dest.is_none(),
    })
}

impl Store {
    /// Copies `params.source_id` to `(params.dest_parent_id, params.dest_name)` as
    /// metadata alone: no object in storage is copied, each blob of the copy gains a
    /// reference under `FOR UPDATE`, and the organization's bytes grow by what the copy
    /// adds, against `params.storage_cap`. A replaced destination goes to the Trash.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::StorageFull`],
    /// [`StoreError::InvalidInput`], or [`StoreError::Database`].
    pub async fn copy_dav_subtree(
        &self,
        params: CopyDavParams<'_>,
    ) -> Result<CopyMoveOutcome, StoreError> {
        self.transaction(async |scope| copy_in_tx(scope, params).await)
            .await
    }

    /// Moves `params.source_id` to `(params.dest_parent_id, params.dest_name)` as a
    /// metadata transaction. Per RFC 4918 §7.5, locks rooted on the moved resource or its
    /// descendants are dropped rather than moved with it. A replaced destination goes to
    /// the Trash.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`], or [`StoreError::Database`].
    pub async fn move_dav_subtree(
        &self,
        params: MoveDavParams<'_>,
    ) -> Result<CopyMoveOutcome, StoreError> {
        self.transaction(async |scope| move_in_tx(scope, params).await)
            .await
    }
}
