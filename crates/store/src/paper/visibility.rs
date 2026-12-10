//! Atomic batch share/unshare (`owner` <-> `workspace`) for `library_items`.
//!
//! Sharing performs an O(1) refcounted metadata copy of the backing WebDAV file into the
//! workspace's `Shared Library` collection (leaving the owner's `/dav/personal/` tree
//! untouched so Zotero sync never breaks) and copies `library_pages` in the same tx.
//! Unsharing rebinds `dav_node_id` back to the owner's personal tree and deletes the
//! managed `Shared Library` copy only when no other `library_items` row references it.
//!
//! Locks follow the strict global rank order:
//! `Users -> DavTree (sorted) -> LibraryItem (sorted) -> Blob (sorted, once) -> OrgStorage`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{DavNode, DavRootKind};
use fvoci_model::paper::PaperVisibilityKind;
use fvoci_model::{WorkspaceRole, new_id};

use super::items::{VISIBLE_SELECT, VisibleLibraryItemRow, decode_visible_item_row};
use super::pages::{
    copy_pages_and_job_in_tx, ensure_managed_collection_in_tx, ensure_personal_root_in_tx,
    ensure_workspace_root_in_tx, find_root_in_tx,
};
use crate::Store;
use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::find_child_in_tx;
use crate::dav::tree;
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::library_items::item_lock_key;
use crate::storage_quota;

const SHARED_LIBRARY_DIR: &str = "Shared Library";
const PERSONAL_LIBRARY_DIR: &str = "Library";
/// Why an item whose file is in the Trash is not shared: the file is restored first.
const FILE_IN_TRASH: &str = "the item's file is in the Trash: restore it to share the item";

/// Result of [`Store::batch_set_library_visibility`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchVisibilityResult {
    /// Updated items in deduplicated request order.
    pub updated: Vec<VisibleLibraryItemRow>,
    /// Requested item keys not owned by the caller (or scoped to another workspace).
    pub not_found: Vec<String>,
    /// S3 blob paths whose `ref_count` dropped to `0` on unshare (delete after commit).
    pub zeroed_blob_paths: Vec<String>,
}

async fn clone_node_prelocked_in_tx(
    scope: &mut Scope<'_>,
    src: &DavNode,
    dest_parent: &DavNode,
    dest_name: &str,
    actor_id: &str,
) -> Result<String, StoreError> {
    let Some(blob_id) = src.blob_id.as_deref() else {
        return Err(StoreError::InvalidInput("source DAV node has no blob"));
    };
    let now = scope.now_millis();
    let (new_node_id, etag) = (new_id(), new_id());
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, size, etag, \
          content_type, display_name, is_metadata_hidden, created_by, created_at, updated_at) \
         VALUES (",
    );
    ins.bind(Id(&new_node_id))
        .push_bind(", ", dest_parent.root_kind.as_str())
        .push_bind(
            ", ",
            OptId(dest_parent.owner_id.as_deref().unwrap_or_default()),
        )
        .push_bind(
            ", ",
            OptId(dest_parent.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", ", Id(&dest_parent.id))
        .push_bind(", ", dest_name)
        .push(", 'resource'")
        .push_bind(", ", Id(blob_id))
        .push_bind(", ", src.size)
        .push_bind(", ", &etag)
        .push_bind(", ", &src.content_type)
        .push_bind(", ", Param::OptText(src.display_name.clone()))
        .push(", false")
        .push_bind(", ", OptId(actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(ins).await?;
    copy_pages_and_job_in_tx(scope, &src.id, &new_node_id, &etag, now).await?;
    Ok(new_node_id)
}

async fn find_personal_node_for_blob_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    blob_id: &str,
) -> Result<Option<DavNode>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE root_kind = 'personal' AND kind = 'resource' \
         AND deleted_at IS NULL AND NOT is_metadata_hidden AND owner_id = ",
    ]);
    sql.bind(Id(owner_id))
        .push_bind(" AND blob_id = ", Id(blob_id))
        .push(" ORDER BY created_at ASC LIMIT 1");
    scope.first(sql).await
}

async fn unique_managed_name_in_tx(
    scope: &mut Scope<'_>,
    dir_id: &str,
    item_key: &str,
    base_name: &str,
) -> Result<String, StoreError> {
    let stripped = base_name
        .strip_prefix(&format!("{item_key}-"))
        .unwrap_or(base_name);
    let candidate = format!("{item_key}-{stripped}");
    if find_child_in_tx(scope, dir_id, &candidate).await?.is_none() {
        return Ok(candidate);
    }
    Ok(format!("{item_key}-{}-{stripped}", &new_id()[28..])) // Its random end, not its time.
}

async fn check_non_guest_workspace_member_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    caller_id: &str,
) -> Result<(), StoreError> {
    let mut member = scope.sql(
        "SELECT 1 FROM workspace_members AS wm JOIN workspaces AS w ON w.id = wm.workspace_id \
         WHERE w.deleted_at IS NULL AND wm.workspace_id = ",
    );
    member
        .bind(Id(workspace_id))
        .push_bind(" AND wm.user_id = ", Id(caller_id))
        .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str());
    if scope.exists(member).await? {
        Ok(())
    } else {
        Err(StoreError::not_found("workspace"))
    }
}

/// The caller's items of `sorted_keys`, held under `lock` if given: read unheld first to find
/// the trees of their files, held before the items as a WebDAV `PUT` or `DELETE` holds them.
async fn owner_items_in_tx(
    scope: &mut Scope<'_>,
    caller_id: &str,
    sorted_keys: &[(ZoteroLibraryId, ZoteroItemKey)],
    lock: Option<RowLock>,
) -> Result<HashMap<(ZoteroLibraryId, ZoteroItemKey), LibraryItem>, StoreError> {
    let mut sql = scope.sql(
        "SELECT org_id, owner_id, library_id, item_key, visibility, workspace_id, \
         title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, \
         updated_at FROM library_items WHERE owner_id = ",
    );
    sql.bind(Id(caller_id))
        .push(" AND (library_id, item_key) IN (");
    for (idx, (lib, key)) in sorted_keys.iter().enumerate() {
        sql.push_bind(if idx == 0 { "(" } else { ", (" }, lib.to_string())
            .push_bind(", ", key.as_str())
            .push(")");
    }
    sql.push(") ORDER BY library_id ASC, item_key ASC");
    if let Some(lock) = lock {
        let lock_keys: Vec<String> = sorted_keys
            .iter()
            .map(|(lib, key)| item_lock_key(caller_id, *lib, key.as_str()))
            .collect();
        sql.push_lock(scope.rows_lock(
            LockRank::LibraryItem,
            lock_keys.iter().map(String::as_str),
            lock,
        ));
    }
    let rows: Vec<LibraryItem> = scope.all(sql).await?;
    Ok(rows
        .into_iter()
        .map(|it| ((it.library_id, it.item_key.clone()), it))
        .collect())
}

struct BatchContext<'a> {
    workspace_id: &'a str,
    desired: &'a LibraryVisibility,
    personal_root: Option<&'a DavNode>,
    workspace_root: Option<&'a DavNode>,
    shared_dir_id: Option<String>,
    storage_cap: i64,
}

async fn resolve_node_prelocked_in_tx(
    scope: &mut Scope<'_>,
    item: &LibraryItem,
    src: &DavNode,
    ctx: &BatchContext<'_>,
) -> Result<(String, bool), StoreError> {
    let (root, folder) = match ctx.desired {
        LibraryVisibility::Workspace(_) => (ctx.workspace_root, SHARED_LIBRARY_DIR),
        LibraryVisibility::Owner => {
            if let Some(bid) = src.blob_id.as_deref()
                && let Some(reused) =
                    find_personal_node_for_blob_in_tx(scope, &item.owner_id, bid).await?
            {
                return Ok((reused.id, false));
            }
            (ctx.personal_root, PERSONAL_LIBRARY_DIR)
        }
    };
    let root = root.ok_or_else(|| StoreError::not_found("dav_root"))?;
    let dir = ensure_managed_collection_in_tx(scope, root, folder, &item.owner_id).await?;
    let name = unique_managed_name_in_tx(scope, &dir.id, item.item_key.as_str(), &src.name).await?;
    let id = clone_node_prelocked_in_tx(scope, src, &dir, &name, &item.owner_id).await?;
    Ok((id, true))
}

async fn apply_batch_transitions_in_tx(
    scope: &mut Scope<'_>,
    ctx: &BatchContext<'_>,
    changing: &[LibraryItem],
    sources: &HashMap<String, DavNode>,
    locked_blobs: &[(String, String, i64, i64)],
) -> Result<Vec<String>, StoreError> {
    let mut blob_deltas: Vec<(String, Option<String>, i64)> = Vec::new();
    let mut net_bytes = 0_i64;
    let mut cleanup: BTreeMap<String, DavNode> = BTreeMap::new();
    let now = scope.now_millis();
    let (vis_str, ws_val) = match ctx.desired {
        LibraryVisibility::Owner => ("owner", ""),
        LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
    };
    for item in changing {
        let src = item.dav_node_id.as_deref().and_then(|n| sources.get(n));
        let new_node_id = match src {
            Some(node) => {
                if node.root_kind == DavRootKind::Workspace
                    && node.workspace_id.as_deref() == Some(ctx.workspace_id)
                    && ctx
                        .shared_dir_id
                        .as_deref()
                        .is_some_and(|sid| node.parent_id.as_deref() == Some(sid))
                {
                    cleanup.insert(node.id.clone(), node.clone());
                }
                let (nid, cloned) = resolve_node_prelocked_in_tx(scope, item, node, ctx).await?;
                if cloned {
                    if let Some(bid) = node.blob_id.as_deref() {
                        blob_deltas.push((bid.to_owned(), None, 1));
                    }
                    net_bytes = net_bytes.saturating_add(node.size);
                }
                Some(nid)
            }
            None => None,
        };
        let mut upd = scope.sql("UPDATE library_items SET visibility = ");
        upd.bind(vis_str)
            .push_bind(", workspace_id = ", OptId(ws_val))
            .push_bind(
                ", dav_node_id = ",
                OptId(new_node_id.as_deref().unwrap_or_default()),
            )
            .push_bind(", updated_at = ", Time(now))
            .push_bind(" WHERE owner_id = ", Id(&item.owner_id))
            .push_bind(" AND library_id = ", item.library_id.to_string())
            .push_bind(" AND item_key = ", item.item_key.as_str());
        scope.execute(upd).await?;
    }
    for (old_id, old_node) in cleanup {
        let mut ref_check = scope.sql("SELECT 1 FROM library_items WHERE dav_node_id = ");
        ref_check.bind(Id(&old_id));
        if scope.exists(ref_check).await? {
            continue;
        }
        let mut del = scope.sql("DELETE FROM dav_nodes WHERE id = ");
        del.bind(Id(&old_id));
        scope.execute(del).await?;
        if let Some(bid) = old_node.blob_id.as_deref() {
            blob_deltas.push((bid.to_owned(), None, -1));
        }
        net_bytes = net_bytes.saturating_sub(old_node.size);
    }
    let zeroed = if blob_deltas.is_empty() {
        Vec::new()
    } else {
        blobs::apply_locked_deltas_in_tx(scope, locked_blobs, &blob_deltas)
            .await?
            .ok_or_else(|| StoreError::not_found("blob"))?
    };
    if net_bytes > 0 {
        let res =
            storage_quota::reserve_in_tx(scope, net_bytes, ctx.storage_cap, now + 60_000).await?;
        storage_quota::settle_in_tx(scope, &res.id, net_bytes, ctx.storage_cap).await?;
    } else if net_bytes < 0 {
        storage_quota::adjust_used_bytes_in_tx(scope, None, net_bytes).await?;
    }
    Ok(zeroed)
}

async fn run_visibility_batch_in_tx(
    scope: &mut Scope<'_>,
    caller_id: &str,
    workspace_id: &str,
    unique_items: &[(ZoteroLibraryId, ZoteroItemKey)],
    sorted_keys: &[(ZoteroLibraryId, ZoteroItemKey)],
    target: PaperVisibilityKind,
    storage_cap: i64,
) -> Result<BatchVisibilityResult, StoreError> {
    check_non_guest_workspace_member_in_tx(scope, workspace_id, caller_id).await?;
    let desired = match target {
        PaperVisibilityKind::Owner => LibraryVisibility::Owner,
        PaperVisibilityKind::Workspace => LibraryVisibility::Workspace(workspace_id.to_owned()),
    };
    let personal_root = match target {
        PaperVisibilityKind::Owner => Some(ensure_personal_root_in_tx(scope, caller_id).await?),
        PaperVisibilityKind::Workspace => {
            find_root_in_tx(scope, DavRootKind::Personal, caller_id).await?
        }
    };
    let workspace_root = match target {
        PaperVisibilityKind::Workspace => {
            Some(ensure_workspace_root_in_tx(scope, workspace_id, caller_id).await?)
        }
        PaperVisibilityKind::Owner => {
            find_root_in_tx(scope, DavRootKind::Workspace, workspace_id).await?
        }
    };
    let peeked = owner_items_in_tx(scope, caller_id, sorted_keys, None).await?;
    let tree_nodes: BTreeSet<&str> = personal_root
        .iter()
        .chain(workspace_root.iter())
        .map(|r| r.id.as_str())
        .chain(peeked.values().filter_map(|it| it.dav_node_id.as_deref()))
        .collect();
    // The root of the space the items go to was made above: there is a tree to hold.
    tree::lock_trees_in_tx(scope, &tree_nodes.iter().copied().collect::<Vec<_>>()).await?;
    let locked_items =
        owner_items_in_tx(scope, caller_id, sorted_keys, Some(RowLock::Update)).await?;
    // A file given to an item between the two reads is of a tree not held: try again.
    let held = |it: &LibraryItem| {
        it.dav_node_id
            .as_deref()
            .is_none_or(|n| tree_nodes.contains(n))
    };
    if !locked_items.values().all(held) {
        return Err(StoreError::not_found("dav_node"));
    }
    let (mut not_found, mut touched, mut changing) = (Vec::new(), Vec::new(), Vec::new());
    for (lib_id, key) in unique_items {
        let Some(item) = locked_items.get(&(*lib_id, key.clone())) else {
            not_found.push(key.as_str().to_owned());
            continue;
        };
        if let LibraryVisibility::Workspace(ref ws) = item.visibility
            && ws != workspace_id
        {
            not_found.push(key.as_str().to_owned());
            continue;
        }
        touched.push((*lib_id, key.clone()));
        if item.visibility != desired {
            changing.push(item.clone());
        }
    }
    let zeroed_blob_paths = if changing.is_empty() {
        Vec::new()
    } else {
        execute_changing_items_in_tx(
            scope,
            &changing,
            workspace_id,
            &desired,
            personal_root.as_ref(),
            workspace_root.as_ref(),
            storage_cap,
        )
        .await?
    };
    let mut updated = Vec::with_capacity(touched.len());
    for (lib_id, key) in touched {
        let mut reload = scope.sql([VISIBLE_SELECT, "WHERE li.owner_id = "]);
        reload
            .bind(Id(caller_id))
            .push_bind(" AND li.library_id = ", lib_id.to_string())
            .push_bind(" AND li.item_key = ", key.as_str());
        if let Some(row) = scope.fetch_optional(reload).await? {
            updated.push(decode_visible_item_row(&row)?);
        }
    }
    Ok(BatchVisibilityResult {
        updated,
        not_found,
        zeroed_blob_paths,
    })
}

async fn execute_changing_items_in_tx(
    scope: &mut Scope<'_>,
    changing: &[LibraryItem],
    workspace_id: &str,
    desired: &LibraryVisibility,
    personal_root: Option<&DavNode>,
    workspace_root: Option<&DavNode>,
    storage_cap: i64,
) -> Result<Vec<String>, StoreError> {
    let src_ids: Vec<&str> = changing
        .iter()
        .filter_map(|it| it.dav_node_id.as_deref())
        .collect();
    if matches!(desired, LibraryVisibility::Workspace(_))
        && crate::dav::trash::any_in_trash_in_tx(scope, &src_ids).await?
    {
        return Err(StoreError::InvalidInput(FILE_IN_TRASH));
    }
    let sources: HashMap<String, DavNode> = if src_ids.is_empty() {
        HashMap::new()
    } else {
        let mut sql = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id IN ("]);
        sql.bind_list(src_ids.iter().map(|id| Id(id))).push(")");
        let nodes: Vec<DavNode> = scope.all(sql).await?;
        nodes.into_iter().map(|n| (n.id.clone(), n)).collect()
    };
    let blob_ids: Vec<&str> = sources
        .values()
        .filter_map(|n| n.blob_id.as_deref())
        .collect();
    let locked_blobs = if blob_ids.is_empty() {
        Vec::new()
    } else {
        blobs::lock_blobs_in_tx(scope, &blob_ids).await?
    };
    let shared_dir_id = match workspace_root {
        Some(ws_root) => find_child_in_tx(scope, &ws_root.id, SHARED_LIBRARY_DIR)
            .await?
            .map(|d| d.id),
        None => None,
    };
    let ctx = BatchContext {
        workspace_id,
        desired,
        personal_root,
        workspace_root,
        shared_dir_id,
        storage_cap,
    };
    apply_batch_transitions_in_tx(scope, &ctx, changing, &sources, &locked_blobs).await
}

impl Store {
    /// Atomically changes visibility (`owner` <-> `workspace`) for one or more library items
    /// owned by `caller_id` within `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `workspace_id` does not exist or `caller_id` is
    /// not a non-guest member, [`StoreError::StorageFull`] if sharing exceeds org quota, or
    /// [`StoreError::Database`].
    pub async fn batch_set_library_visibility(
        &self,
        caller_id: &str,
        workspace_id: &str,
        items: &[(ZoteroLibraryId, ZoteroItemKey)],
        target: PaperVisibilityKind,
        storage_cap: i64,
    ) -> Result<BatchVisibilityResult, StoreError> {
        let mut seen = BTreeSet::new();
        let mut unique_items = Vec::with_capacity(items.len());
        for (lib_id, key) in items {
            if seen.insert((lib_id.to_string(), key.as_str().to_owned())) {
                unique_items.push((*lib_id, key.clone()));
            }
        }
        if unique_items.is_empty() {
            return Ok(BatchVisibilityResult::default());
        }
        let mut sorted_keys = unique_items.clone();
        sorted_keys.sort_by_cached_key(|(lib, key)| (lib.to_string(), key.as_str().to_owned()));
        self.transaction(async |scope| {
            run_visibility_batch_in_tx(
                scope,
                caller_id,
                workspace_id,
                &unique_items,
                &sorted_keys,
                target,
                storage_cap,
            )
            .await
        })
        .await
    }
}
