//! Atomic batch share/unshare (`owner` <-> `workspace`) for `library_items`.
//!
//! Sharing performs an O(1) refcounted metadata copy of the backing WebDAV file into the
//! workspace's `Shared Library` collection (leaving the owner's `/dav/personal/` tree
//! untouched so Zotero sync never breaks) and copies `library_pages` in the same tx.
//! Unsharing rebinds `dav_node_id` back to the owner's personal tree and deletes the
//! managed workspace copy, cascading its `library_pages` atomically.

use std::collections::BTreeSet;

use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
};
use fvoci_model::dav::{DavNode, DavRootKind};
use fvoci_model::paper::PaperVisibilityKind;
use fvoci_model::{WorkspaceRole, new_id};

use super::items::{VISIBLE_SELECT, VisibleLibraryItemRow, decode_visible_item_row};
use crate::Store;
use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::find_child_in_tx;
use crate::dav::tree;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::storage_quota;

const SHARED_LIBRARY_DIR: &str = "Shared Library";
const PERSONAL_LIBRARY_DIR: &str = "Library";

/// Result of [`Store::batch_set_library_visibility`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchVisibilityResult {
    /// Updated items in request order.
    pub updated: Vec<VisibleLibraryItemRow>,
    /// Requested item keys not owned by the caller.
    pub not_found: Vec<String>,
    /// S3 blob paths whose `ref_count` dropped to `0` on unshare (delete after commit).
    pub zeroed_blob_paths: Vec<String>,
}

async fn ensure_managed_collection_in_tx(
    scope: &mut Scope<'_>,
    root: &DavNode,
    name: &str,
    actor_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(existing) = find_child_in_tx(scope, &root.id, name).await? {
        return Ok(existing);
    }
    let now = scope.now_millis();
    let id = new_id();
    let etag = new_id();
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, size, etag, \
          content_type, is_metadata_hidden, created_by, created_at, updated_at) VALUES (",
    );
    ins.bind(Id(&id))
        .push_bind(", ", root.root_kind.as_str())
        .push_bind(", ", OptId(root.owner_id.as_deref().unwrap_or_default()))
        .push_bind(
            ", ",
            OptId(root.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", ", Id(&root.id))
        .push_bind(", ", name)
        .push(", 'collection', NULL, 0")
        .push_bind(", ", &etag)
        .push(", 'httpd/unix-directory', false")
        .push_bind(", ", OptId(actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT DO NOTHING");
    scope.execute(ins).await?;
    find_child_in_tx(scope, &root.id, name)
        .await?
        .ok_or(StoreError::NoRows)
}

async fn copy_pages_and_job_in_tx(
    scope: &mut Scope<'_>,
    src_id: &str,
    dst_id: &str,
    dst_etag: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut cp_pages = scope.sql(
        "INSERT INTO library_pages \
         (dav_node_id, page_number, content_text, search_vector, analyzer_version, source_etag, updated_at) \
         SELECT ",
    );
    cp_pages
        .bind(Id(dst_id))
        .push(", page_number, content_text, search_vector, analyzer_version, ")
        .bind(dst_etag)
        .push_bind(", ", Time(now))
        .push_bind(" FROM library_pages WHERE dav_node_id = ", Id(src_id));
    scope.execute(cp_pages).await?;

    let mut cp_job = scope.sql(
        "INSERT INTO library_ingest_jobs \
         (id, dav_node_id, node_etag, job_kind, status, attempts, max_attempts, next_attempt_at, \
          leased_until, skip_reason, dead_letter_reason, page_count, created_at, updated_at) \
         SELECT ",
    );
    cp_job
        .bind(Id(&new_id()))
        .push_bind(", ", Id(dst_id))
        .push_bind(", ", dst_etag)
        .push(
            ", job_kind, CASE WHEN status = 'running' THEN 'pending' ELSE status END, \
             0, max_attempts, ",
        )
        .bind(Time(now))
        .push(", NULL, skip_reason, dead_letter_reason, page_count, ")
        .bind(Time(now))
        .push_bind(", ", Time(now))
        .push_bind(" FROM library_ingest_jobs WHERE dav_node_id = ", Id(src_id));
    scope.execute(cp_job).await?;
    Ok(())
}

async fn clone_node_for_visibility_in_tx(
    scope: &mut Scope<'_>,
    src: &DavNode,
    dest_parent: &DavNode,
    dest_name: &str,
    actor_id: &str,
    storage_cap: i64,
) -> Result<DavNode, StoreError> {
    let Some(blob_id) = src.blob_id.as_deref() else {
        return Err(StoreError::InvalidInput("source DAV node has no blob"));
    };
    let locked = blobs::lock_blobs_in_tx(scope, &[blob_id]).await?;
    let now = scope.now_millis();
    let new_node_id = new_id();
    let etag = new_id();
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

    let deltas = vec![(blob_id.to_owned(), None, 1_i64)];
    blobs::apply_locked_deltas_in_tx(scope, &locked, &deltas)
        .await?
        .ok_or_else(|| StoreError::not_found("blob"))?;
    if src.size > 0 {
        let expires = now.saturating_add(60_000);
        let res = storage_quota::reserve_in_tx(scope, src.size, storage_cap, expires).await?;
        storage_quota::settle_in_tx(scope, &res.id, src.size, storage_cap).await?;
    }
    copy_pages_and_job_in_tx(scope, &src.id, &new_node_id, &etag, now).await?;
    let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
    sel.bind(Id(&new_node_id));
    scope.first(sel).await?.ok_or(StoreError::NoRows)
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
         AND NOT is_metadata_hidden AND owner_id = ",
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
    let prefix = format!("{item_key}-");
    let stripped = base_name.strip_prefix(&prefix).unwrap_or(base_name);
    let candidate = format!("{item_key}-{stripped}");
    if find_child_in_tx(scope, dir_id, &candidate).await?.is_none() {
        return Ok(candidate);
    }
    Ok(format!("{item_key}-{}-{stripped}", &new_id()[..8]))
}

async fn resolve_target_node_in_tx(
    scope: &mut Scope<'_>,
    item: &LibraryItem,
    desired: &LibraryVisibility,
    src: &DavNode,
    personal_root: Option<&DavNode>,
    workspace_root: Option<&DavNode>,
    storage_cap: i64,
) -> Result<(String, Option<String>), StoreError> {
    let cleanup = (src.root_kind == DavRootKind::Workspace).then(|| src.id.clone());
    match desired {
        LibraryVisibility::Workspace(_) => {
            let ws_root = workspace_root.ok_or_else(|| StoreError::not_found("dav_root"))?;
            let dir =
                ensure_managed_collection_in_tx(scope, ws_root, SHARED_LIBRARY_DIR, &item.owner_id)
                    .await?;
            let name = unique_managed_name_in_tx(scope, &dir.id, item.item_key.as_str(), &src.name)
                .await?;
            let cloned = clone_node_for_visibility_in_tx(
                scope,
                src,
                &dir,
                &name,
                &item.owner_id,
                storage_cap,
            )
            .await?;
            Ok((cloned.id, cleanup))
        }
        LibraryVisibility::Owner => {
            let reused = match src.blob_id.as_deref() {
                Some(bid) => find_personal_node_for_blob_in_tx(scope, &item.owner_id, bid).await?,
                None => None,
            };
            let node = if let Some(n) = reused {
                n
            } else {
                let p_root = personal_root.ok_or_else(|| StoreError::not_found("dav_root"))?;
                let dir = ensure_managed_collection_in_tx(
                    scope,
                    p_root,
                    PERSONAL_LIBRARY_DIR,
                    &item.owner_id,
                )
                .await?;
                let name =
                    unique_managed_name_in_tx(scope, &dir.id, item.item_key.as_str(), &src.name)
                        .await?;
                clone_node_for_visibility_in_tx(
                    scope,
                    src,
                    &dir,
                    &name,
                    &item.owner_id,
                    storage_cap,
                )
                .await?
            };
            Ok((node.id, cleanup))
        }
    }
}

async fn transition_one_item_in_tx(
    scope: &mut Scope<'_>,
    item: &LibraryItem,
    desired: &LibraryVisibility,
    personal_root: Option<&DavNode>,
    workspace_root: Option<&DavNode>,
    storage_cap: i64,
    zeroed_blobs: &mut Vec<String>,
) -> Result<(), StoreError> {
    if &item.visibility == desired {
        return Ok(());
    }
    let old_node: Option<DavNode> = match item.dav_node_id.as_deref() {
        Some(node_id) => {
            let mut q = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
            q.bind(Id(node_id));
            scope.first(q).await?
        }
        None => None,
    };
    let (new_node_id, old_managed) = match old_node {
        Some(ref src) => {
            let (nid, clean) = resolve_target_node_in_tx(
                scope,
                item,
                desired,
                src,
                personal_root,
                workspace_root,
                storage_cap,
            )
            .await?;
            (Some(nid), clean)
        }
        None => (None, None),
    };
    let now = scope.now_millis();
    let (vis_str, ws_val) = match desired {
        LibraryVisibility::Owner => ("owner", ""),
        LibraryVisibility::Workspace(ws) => ("workspace", ws.as_str()),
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
    if let Some(old_ws_node_id) = old_managed {
        let deleted = tree::release_subtree_in_tx(scope, &old_ws_node_id).await?;
        zeroed_blobs.extend(deleted.zeroed_blob_paths);
    }
    Ok(())
}

async fn check_non_guest_workspace_member_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    caller_id: &str,
) -> Result<(), StoreError> {
    let mut member = scope.sql(
        "SELECT 1 FROM workspace_members AS wm \
         JOIN workspaces AS w ON w.id = wm.workspace_id \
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

impl Store {
    /// Atomically changes visibility (`owner` <-> `workspace`) for one or more library items
    /// owned by `caller_id`. Only the caller's own items are ever touched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the target workspace does not exist or `caller_id`
    /// is not a non-guest member, [`StoreError::StorageFull`] if sharing exceeds org quota,
    /// or [`StoreError::Database`].
    pub async fn batch_set_library_visibility(
        &self,
        caller_id: &str,
        items: &[(ZoteroLibraryId, ZoteroItemKey)],
        target: PaperVisibilityKind,
        target_workspace_id: Option<&str>,
        storage_cap: i64,
    ) -> Result<BatchVisibilityResult, StoreError> {
        if items.is_empty() {
            return Ok(BatchVisibilityResult {
                updated: Vec::new(),
                not_found: Vec::new(),
                zeroed_blob_paths: Vec::new(),
            });
        }
        let desired = match (target, target_workspace_id) {
            (PaperVisibilityKind::Owner, _) => LibraryVisibility::Owner,
            (PaperVisibilityKind::Workspace, Some(ws)) => {
                LibraryVisibility::Workspace(ws.to_owned())
            }
            (PaperVisibilityKind::Workspace, None) => {
                return Err(StoreError::InvalidInput("workspace_id required to share"));
            }
        };
        let personal_root = self.ensure_personal_root(caller_id).await.ok();
        let workspace_root = match &desired {
            LibraryVisibility::Workspace(ws) => {
                Some(self.ensure_workspace_root(ws, caller_id).await?)
            }
            LibraryVisibility::Owner => None,
        };
        self.transaction(async |scope| {
            if let LibraryVisibility::Workspace(ws) = &desired {
                check_non_guest_workspace_member_in_tx(scope, ws, caller_id).await?;
            }
            let mut tree_nodes: BTreeSet<String> = BTreeSet::new();
            if let Some(ref r) = personal_root {
                tree_nodes.insert(r.id.clone());
            }
            if let Some(ref r) = workspace_root {
                tree_nodes.insert(r.id.clone());
            }
            let mut found = Vec::with_capacity(items.len());
            for (lib_id, key) in items {
                let mut q = scope.sql(
                    "SELECT org_id, owner_id, library_id, item_key, visibility, workspace_id, \
                     title, authors, year::bigint, doi, venue, citekey, dav_node_id, created_at, \
                     updated_at FROM library_items WHERE owner_id = ",
                );
                q.bind(Id(caller_id))
                    .push_bind(" AND library_id = ", lib_id.to_string())
                    .push_bind(" AND item_key = ", key.as_str());
                let item: Option<LibraryItem> = scope.first(q).await?;
                if let Some(ref it) = item
                    && let Some(ref nid) = it.dav_node_id
                {
                    tree_nodes.insert(nid.clone());
                }
                found.push((item, *lib_id, key.clone()));
            }
            if !tree_nodes.is_empty() {
                let refs: Vec<&str> = tree_nodes.iter().map(String::as_str).collect();
                tree::lock_trees_in_tx(scope, &refs).await?;
            }
            let mut zeroed_blob_paths = Vec::new();
            let mut updated = Vec::new();
            let mut not_found = Vec::new();
            for (maybe_item, lib_id, key) in found {
                let Some(item) = maybe_item else {
                    not_found.push(key.as_str().to_owned());
                    continue;
                };
                transition_one_item_in_tx(
                    scope,
                    &item,
                    &desired,
                    personal_root.as_ref(),
                    workspace_root.as_ref(),
                    storage_cap,
                    &mut zeroed_blob_paths,
                )
                .await?;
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
        })
        .await
    }
}
