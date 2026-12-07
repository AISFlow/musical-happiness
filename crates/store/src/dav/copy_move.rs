//! O(1) metadata-only WebDAV `COPY` and `MOVE` transactions with refcount and quota updates.

use std::collections::HashMap;

use fvoci_model::dav::{DavNode, DavNodeKind, is_finder_metadata_chatter};
use fvoci_model::new_id;

use crate::Store;
use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::{collect_subtree_in_tx, find_child_in_tx, lock_dav_nodes_in_tx};
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::storage_quota;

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
        /// Non-empty blob object paths whose `ref_count` dropped to `0` from replacing destination.
        zeroed_blob_paths: Vec<String>,
    },
    /// Destination already existed and `Overwrite: F` was requested -> HTTP 412.
    PreconditionFailed,
    /// Source and destination conflict (e.g. moving/copying a collection into itself or descendant) -> HTTP 403.
    Forbidden(&'static str),
}

struct PreparedTransfer {
    source_tree: Vec<DavNode>,
    dest_parent: DavNode,
    existing_dest: Option<DavNode>,
    dest_tree: Vec<DavNode>,
}

enum TransferMode {
    Copy { depth_zero: bool },
    Move,
}

struct TransferSpec<'a> {
    source_id: &'a str,
    dest_parent_id: &'a str,
    dest_name: &'a str,
    overwrite: bool,
    mode: TransferMode,
}

enum TransferPlan {
    Ready(Box<PreparedTransfer>),
    Early(CopyMoveOutcome),
}

async fn prepare_transfer_in_tx(
    scope: &mut Scope<'_>,
    spec: TransferSpec<'_>,
) -> Result<TransferPlan, StoreError> {
    let full_source = collect_subtree_in_tx(scope, spec.source_id).await?;
    if full_source.is_empty() {
        return Err(StoreError::not_found("dav_source"));
    }
    if matches!(spec.mode, TransferMode::Move) && full_source[0].parent_id.is_none() {
        return Ok(TransferPlan::Early(CopyMoveOutcome::Forbidden(
            "cannot move WebDAV root",
        )));
    }
    if full_source.iter().any(|n| n.id == spec.dest_parent_id) {
        return Ok(TransferPlan::Early(CopyMoveOutcome::Forbidden(
            "cannot copy or move a collection into itself or a descendant",
        )));
    }
    let existing_dest = find_child_in_tx(scope, spec.dest_parent_id, spec.dest_name).await?;
    if let Some(ref dest) = existing_dest {
        if dest.id == spec.source_id {
            return Ok(TransferPlan::Early(CopyMoveOutcome::Forbidden(
                "source and destination are the same resource",
            )));
        }
        if !spec.overwrite {
            return Ok(TransferPlan::Early(CopyMoveOutcome::PreconditionFailed));
        }
    }
    let dest_tree = match &existing_dest {
        Some(dest) => collect_subtree_in_tx(scope, &dest.id).await?,
        None => Vec::new(),
    };
    let source_tree = match spec.mode {
        TransferMode::Copy { depth_zero: true } => vec![full_source[0].clone()],
        TransferMode::Copy { depth_zero: false } | TransferMode::Move => full_source,
    };

    let mut lock_ids: Vec<&str> = vec![spec.dest_parent_id];
    lock_ids.extend(source_tree.iter().map(|n| n.id.as_str()));
    lock_ids.extend(dest_tree.iter().map(|n| n.id.as_str()));
    let locked = lock_dav_nodes_in_tx(scope, &lock_ids).await?;
    let Some(dest_parent) = locked.iter().find(|n| n.id == spec.dest_parent_id).cloned() else {
        return Err(StoreError::not_found("dav_dest_parent"));
    };
    if dest_parent.kind != DavNodeKind::Collection {
        return Err(StoreError::InvalidInput(
            "destination parent is not a collection",
        ));
    }
    Ok(TransferPlan::Ready(Box::new(PreparedTransfer {
        source_tree,
        dest_parent,
        existing_dest,
        dest_tree,
    })))
}

fn subtree_logical_bytes(nodes: &[DavNode]) -> i64 {
    nodes
        .iter()
        .filter(|n| n.kind == DavNodeKind::Resource)
        .map(|n| n.size)
        .fold(0_i64, i64::saturating_add)
}

async fn delete_existing_dest_in_tx(
    scope: &mut Scope<'_>,
    existing_dest: Option<&DavNode>,
) -> Result<bool, StoreError> {
    if let Some(dest) = existing_dest {
        let mut del = scope.sql("DELETE FROM dav_nodes WHERE id = ");
        del.bind(Id(&dest.id));
        scope.execute(del).await?;
        Ok(false)
    } else {
        Ok(true)
    }
}

async fn copy_node_props_in_tx(
    scope: &mut Scope<'_>,
    src_id: &str,
    dst_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO dav_props (node_id, namespace, local_name, value_xml, updated_at) \
         SELECT ",
    );
    sql.bind(Id(dst_id))
        .push(", namespace, local_name, value_xml, ")
        .bind(Time(now))
        .push_bind(" FROM dav_props WHERE node_id = ", Id(src_id));
    scope.execute(sql).await?;
    Ok(())
}

async fn insert_copied_subtree_in_tx(
    scope: &mut Scope<'_>,
    source_tree: &[DavNode],
    dest_parent: &DavNode,
    dest_name: &str,
    actor_id: &str,
    now: i64,
) -> Result<DavNode, StoreError> {
    let mut id_map: HashMap<&str, String> = HashMap::with_capacity(source_tree.len());
    for node in source_tree {
        id_map.insert(node.id.as_str(), new_id());
    }
    let root_dst_id = id_map
        .get(source_tree[0].id.as_str())
        .expect("root mapped")
        .clone();
    for (idx, src) in source_tree.iter().enumerate() {
        let new_node_id = id_map.get(src.id.as_str()).expect("node mapped");
        let (parent_id, name) = if idx == 0 {
            (dest_parent.id.as_str(), dest_name)
        } else {
            let old_parent = src.parent_id.as_deref().unwrap_or_default();
            let mapped = id_map
                .get(old_parent)
                .map_or(dest_parent.id.as_str(), String::as_str);
            (mapped, src.name.as_str())
        };
        let hidden = is_finder_metadata_chatter(name);
        let etag = new_id();
        let mut ins = scope.sql(
            "INSERT INTO dav_nodes \
             (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
              size, etag, content_type, display_name, is_metadata_hidden, created_by, \
              created_at, updated_at) VALUES (",
        );
        ins.bind(Id(new_node_id))
            .push_bind(", ", dest_parent.root_kind.as_str())
            .push_bind(
                ", ",
                OptId(dest_parent.owner_id.as_deref().unwrap_or_default()),
            )
            .push_bind(
                ", ",
                OptId(dest_parent.workspace_id.as_deref().unwrap_or_default()),
            )
            .push_bind(", ", Id(parent_id))
            .push_bind(", ", name)
            .push_bind(", ", src.kind.as_str())
            .push_bind(", ", OptId(src.blob_id.as_deref().unwrap_or_default()))
            .push_bind(", ", src.size)
            .push_bind(", ", &etag)
            .push_bind(", ", &src.content_type)
            .push_bind(", ", Param::OptText(src.display_name.clone()))
            .push_bind(", ", hidden)
            .push_bind(", ", OptId(actor_id))
            .push_bind(", ", Time(now))
            .push_bind(", ", Time(now))
            .push(")");
        scope.execute(ins).await?;
        copy_node_props_in_tx(scope, &src.id, new_node_id, now).await?;
    }
    let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
    sel.bind(Id(&root_dst_id));
    scope.first(sel).await?.ok_or(StoreError::NoRows)
}

async fn rebind_moved_nodes_in_tx(
    scope: &mut Scope<'_>,
    source_tree: &[DavNode],
    dest_parent: &DavNode,
    dest_name: &str,
    now: i64,
) -> Result<DavNode, StoreError> {
    let src_root = &source_tree[0];
    let src_ids: Vec<&str> = source_tree.iter().map(|n| n.id.as_str()).collect();
    // RFC 4918 §7.5: MOVE does not carry locks rooted on moved resources.
    let mut drop_locks = scope.sql("DELETE FROM dav_locks WHERE node_id IN (");
    drop_locks
        .bind_list(src_ids.iter().map(|id| Id(id)))
        .push(")");
    scope.execute(drop_locks).await?;

    let etag = new_id();
    let hidden = is_finder_metadata_chatter(dest_name);
    let mut upd = scope.sql("UPDATE dav_nodes SET parent_id = ");
    upd.bind(Id(&dest_parent.id))
        .push_bind(", name = ", dest_name)
        .push_bind(", is_metadata_hidden = ", hidden)
        .push_bind(", root_kind = ", dest_parent.root_kind.as_str())
        .push_bind(
            ", owner_id = ",
            OptId(dest_parent.owner_id.as_deref().unwrap_or_default()),
        )
        .push_bind(
            ", workspace_id = ",
            OptId(dest_parent.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", etag = ", &etag)
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE id = ", Id(&src_root.id));
    scope.execute(upd).await?;

    if source_tree.len() > 1
        && (src_root.root_kind != dest_parent.root_kind
            || src_root.owner_id != dest_parent.owner_id
            || src_root.workspace_id != dest_parent.workspace_id)
    {
        let mut prop_upd = scope.sql("UPDATE dav_nodes SET root_kind = ");
        prop_upd
            .bind(dest_parent.root_kind.as_str())
            .push_bind(
                ", owner_id = ",
                OptId(dest_parent.owner_id.as_deref().unwrap_or_default()),
            )
            .push_bind(
                ", workspace_id = ",
                OptId(dest_parent.workspace_id.as_deref().unwrap_or_default()),
            )
            .push(" WHERE id IN (")
            .bind_list(source_tree[1..].iter().map(|n| Id(&n.id)))
            .push(")");
        scope.execute(prop_upd).await?;
    }
    let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
    sel.bind(Id(&src_root.id));
    scope.first(sel).await?.ok_or(StoreError::NoRows)
}

impl Store {
    /// Copies `params.source_id` to `(params.dest_parent_id, params.dest_name)` as an O(1)
    /// metadata transaction: zero S3 copies, refcounts incremented under `FOR UPDATE`,
    /// logical bytes reserved and settled through 24B's quota primitive.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::StorageFull`],
    /// [`StoreError::InvalidInput`], or [`StoreError::Database`].
    pub async fn copy_dav_subtree(
        &self,
        params: CopyDavParams<'_>,
    ) -> Result<CopyMoveOutcome, StoreError> {
        self.transaction(async |scope| {
            let plan = match prepare_transfer_in_tx(
                scope,
                TransferSpec {
                    source_id: params.source_id,
                    dest_parent_id: params.dest_parent_id,
                    dest_name: params.dest_name,
                    overwrite: params.overwrite,
                    mode: TransferMode::Copy {
                        depth_zero: params.depth_zero,
                    },
                },
            )
            .await?
            {
                TransferPlan::Ready(plan) => *plan,
                TransferPlan::Early(outcome) => return Ok(outcome),
            };
            let mut blob_deltas: Vec<(String, Option<String>, i64)> = Vec::new();
            for node in &plan.source_tree {
                if let Some(ref blob_id) = node.blob_id {
                    blob_deltas.push((blob_id.clone(), None, 1));
                }
            }
            for node in &plan.dest_tree {
                if let Some(ref blob_id) = node.blob_id {
                    blob_deltas.push((blob_id.clone(), None, -1));
                }
            }
            let blob_ids: Vec<&str> = blob_deltas.iter().map(|(id, _, _)| id.as_str()).collect();
            let locked_blobs = blobs::lock_blobs_in_tx(scope, &blob_ids).await?;
            let created = delete_existing_dest_in_tx(scope, plan.existing_dest.as_ref()).await?;
            let now = scope.now_millis();
            let node = insert_copied_subtree_in_tx(
                scope,
                &plan.source_tree,
                &plan.dest_parent,
                params.dest_name,
                params.actor_id,
                now,
            )
            .await?;
            let zeroed_blob_paths =
                blobs::apply_locked_deltas_in_tx(scope, &locked_blobs, &blob_deltas)
                    .await?
                    .ok_or_else(|| StoreError::not_found("blob"))?;

            let added_bytes = subtree_logical_bytes(&plan.source_tree);
            let freed_bytes = subtree_logical_bytes(&plan.dest_tree);
            if added_bytes > 0 {
                let res = storage_quota::reserve_in_tx(
                    scope,
                    added_bytes,
                    params.storage_cap,
                    now.saturating_add(60_000),
                )
                .await?;
                storage_quota::settle_in_tx(scope, &res.id, added_bytes, params.storage_cap)
                    .await?;
            }
            if freed_bytes > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -freed_bytes).await?;
            }
            Ok(CopyMoveOutcome::Done {
                node: Box::new(node),
                created,
                zeroed_blob_paths,
            })
        })
        .await
    }

    /// Moves `params.source_id` to `(params.dest_parent_id, params.dest_name)` as an O(1)
    /// metadata transaction. Per RFC 4918 §7.5, locks rooted on the moved resource or its
    /// descendants are dropped rather than moved with it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`], or [`StoreError::Database`].
    pub async fn move_dav_subtree(
        &self,
        params: MoveDavParams<'_>,
    ) -> Result<CopyMoveOutcome, StoreError> {
        self.transaction(async |scope| {
            let plan = match prepare_transfer_in_tx(
                scope,
                TransferSpec {
                    source_id: params.source_id,
                    dest_parent_id: params.dest_parent_id,
                    dest_name: params.dest_name,
                    overwrite: params.overwrite,
                    mode: TransferMode::Move,
                },
            )
            .await?
            {
                TransferPlan::Ready(plan) => *plan,
                TransferPlan::Early(outcome) => return Ok(outcome),
            };
            let dest_deltas: Vec<(String, Option<String>, i64)> = plan
                .dest_tree
                .iter()
                .filter_map(|n| n.blob_id.clone().map(|b| (b, None, -1)))
                .collect();
            let dest_blob_ids: Vec<&str> =
                dest_deltas.iter().map(|(id, _, _)| id.as_str()).collect();
            let locked_blobs = blobs::lock_blobs_in_tx(scope, &dest_blob_ids).await?;
            let created = delete_existing_dest_in_tx(scope, plan.existing_dest.as_ref()).await?;
            let now = scope.now_millis();
            let node = rebind_moved_nodes_in_tx(
                scope,
                &plan.source_tree,
                &plan.dest_parent,
                params.dest_name,
                now,
            )
            .await?;
            let zeroed_blob_paths =
                blobs::apply_locked_deltas_in_tx(scope, &locked_blobs, &dest_deltas)
                    .await?
                    .unwrap_or_default();
            let freed_bytes = subtree_logical_bytes(&plan.dest_tree);
            if freed_bytes > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -freed_bytes).await?;
            }
            Ok(CopyMoveOutcome::Done {
                node: Box::new(node),
                created,
                zeroed_blob_paths,
            })
        })
        .await
    }
}
