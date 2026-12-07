//! WebDAV tree node queries, root creation, keyset pagination, `MKCOL`, and `DELETE`.

use std::collections::BTreeSet;

use fvoci_model::dav::{
    DAV_MAX_PROPS_BYTES_PER_NODE, DavNode, DavNodeKind, DavRootKind, is_finder_metadata_chatter,
};
use fvoci_model::new_id;

use crate::Store;
use crate::blobs;
use crate::dav::DAV_NODE_COLUMNS;
use crate::db::{FromRow, Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;
use crate::storage_quota;

/// Result of resolving a WebDAV path from a root collection down a sequence of segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavPathLookup {
    /// Existing nodes from the root down to the target's parent (inclusive).
    /// When `segments` is empty, `ancestors` is empty and `target` is `Some(root)`.
    pub ancestors: Vec<DavNode>,
    /// The resolved node at the full path, or `None` if unmapped.
    pub target: Option<DavNode>,
    /// `true` if any intermediate parent segment did not exist or was not a collection
    /// (so `PUT`/`MKCOL`/`COPY`/`MOVE` must answer `409 Conflict`).
    pub missing_parent: bool,
}

/// Result of deleting a WebDAV node (and any descendants of a collection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteDavOutcome {
    /// Number of `dav_nodes` rows deleted (root + descendants).
    pub deleted_nodes: u64,
    /// Total logical bytes freed from `org_storage.used_bytes`.
    pub freed_bytes: i64,
    /// Content-addressed `blobs/{blob_id}` paths whose `ref_count` dropped to `0`
    /// (already doomed in `loose_objects`; caller should delete from S3 after commit).
    pub zeroed_blob_paths: Vec<String>,
}

/// Locks the sorted unique set of `dav_nodes` IDs under `LockRank::DavNode`.
pub(crate) async fn lock_dav_nodes_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
) -> Result<Vec<DavNode>, StoreError> {
    let unique: Vec<&str> = node_ids
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if unique.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id IN ("]);
    sql.bind_list(unique.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(LockRank::DavNode, unique.iter().copied(), RowLock::Update));
    scope.all(sql).await
}

/// Fetches `(parent_id, name)` child node without locking (for pre-lock ID discovery).
pub(crate) async fn find_child_in_tx(
    scope: &mut Scope<'_>,
    parent_id: &str,
    name: &str,
) -> Result<Option<DavNode>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE parent_id = ",
    ]);
    sql.bind(Id(parent_id)).push_bind(" AND name = ", name);
    scope.first(sql).await
}

/// Collects all descendant nodes of `root_id` (including `root_id` itself).
pub(crate) async fn collect_subtree_in_tx(
    scope: &mut Scope<'_>,
    root_id: &str,
) -> Result<Vec<DavNode>, StoreError> {
    let mut sql = scope.sql([
        "WITH RECURSIVE tree AS (\
           SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE id = ",
    ]);
    sql.bind(Id(root_id)).push(
        " UNION ALL \
           SELECT c.id, c.org_id, c.root_kind, c.owner_id, c.workspace_id, \
                  c.parent_id, c.name, c.kind, c.blob_id, c.size, c.etag, \
                  c.content_type, c.display_name, c.is_metadata_hidden, \
                  c.created_by, c.created_at, c.updated_at \
           FROM dav_nodes AS c \
           JOIN tree AS t ON c.parent_id = t.id\
         ) SELECT ",
    );
    sql.push(DAV_NODE_COLUMNS).push(" FROM tree");
    scope.all(sql).await
}

/// Returns `true` if `sqlx::Error` is a PostgreSQL unique violation (`23505`).
pub(crate) fn is_unique_violation(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Database(sqlx::Error::Database(db)) if db.is_unique_violation()
    )
}

impl Store {
    /// Lazily materializes and returns the member's private personal root collection in
    /// the handle's scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn ensure_personal_root(&self, owner_id: &str) -> Result<DavNode, StoreError> {
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let id = new_id();
            let etag = new_id();
            let mut ins = scope.sql(
                "INSERT INTO dav_nodes \
                 (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
                  size, etag, content_type, is_metadata_hidden, created_by, created_at, \
                  updated_at) VALUES (",
            );
            ins.bind(Id(&id))
                .push_bind(", ", DavRootKind::Personal.as_str())
                .push_bind(", ", Id(owner_id))
                .push(", NULL, NULL, '', 'collection', NULL, 0")
                .push_bind(", ", &etag)
                .push(", 'httpd/unix-directory', false")
                .push_bind(", ", Id(owner_id))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(") ON CONFLICT DO NOTHING");
            scope.execute(ins).await?;

            let mut sel = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE parent_id IS NULL AND root_kind = 'personal' AND owner_id = ",
            ]);
            sel.bind(Id(owner_id));
            scope.first(sel).await?.ok_or(StoreError::NoRows)
        })
        .await
    }

    /// Lazily materializes and returns a shared workspace root collection in the handle's
    /// scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`], [`StoreError::NotFound`], or [`StoreError::Database`].
    pub async fn ensure_workspace_root(
        &self,
        workspace_id: &str,
        actor_id: &str,
    ) -> Result<DavNode, StoreError> {
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let id = new_id();
            let etag = new_id();
            let mut ins = scope.sql(
                "INSERT INTO dav_nodes \
                 (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
                  size, etag, content_type, is_metadata_hidden, created_by, created_at, \
                  updated_at) VALUES (",
            );
            ins.bind(Id(&id))
                .push_bind(", ", DavRootKind::Workspace.as_str())
                .push(", NULL")
                .push_bind(", ", Id(workspace_id))
                .push(", NULL, '', 'collection', NULL, 0")
                .push_bind(", ", &etag)
                .push(", 'httpd/unix-directory', false")
                .push_bind(", ", OptId(actor_id))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(") ON CONFLICT DO NOTHING");
            scope
                .execute(ins)
                .await
                .map_err(|e| e.missing_reference("workspace"))?;

            let mut sel = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE parent_id IS NULL AND root_kind = 'workspace' AND workspace_id = ",
            ]);
            sel.bind(Id(workspace_id));
            scope.first(sel).await?.ok_or(StoreError::NoRows)
        })
        .await
    }

    /// Loads one `dav_nodes` row by ID inside the scoped organization.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn get_dav_node(&self, node_id: &str) -> Result<Option<DavNode>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
            sql.bind(Id(node_id));
            match scope.fetch_optional(sql).await {
                Ok(Some(row)) => DavNode::from_row(&row).map(Some),
                Ok(None) | Err(StoreError::InvalidId(_)) => Ok(None),
                Err(err) => Err(err),
            }
        })
        .await
    }

    /// Walks `segments` from `root_id` inside one read snapshot, returning the chain of
    /// existing ancestor nodes, the resolved target (if any), and whether an intermediate
    /// parent collection was missing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `root_id` does not exist, or [`StoreError::Database`].
    pub async fn resolve_dav_path(
        &self,
        root_id: &str,
        segments: &[&str],
    ) -> Result<DavPathLookup, StoreError> {
        self.with_conn(async |scope| {
            let mut root_sql =
                scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
            root_sql.bind(Id(root_id));
            let root: DavNode = scope
                .first(root_sql)
                .await?
                .ok_or_else(|| StoreError::not_found("dav_root"))?;
            if segments.is_empty() {
                return Ok(DavPathLookup {
                    ancestors: Vec::new(),
                    target: Some(root),
                    missing_parent: false,
                });
            }
            let mut ancestors = Vec::with_capacity(segments.len());
            let mut current = root;
            for (idx, &seg) in segments.iter().enumerate() {
                let is_last = idx + 1 == segments.len();
                if current.kind != DavNodeKind::Collection {
                    return Ok(DavPathLookup {
                        ancestors,
                        target: None,
                        missing_parent: true,
                    });
                }
                let next = find_child_in_tx(scope, &current.id, seg).await?;
                ancestors.push(current);
                match next {
                    Some(node) if is_last => {
                        return Ok(DavPathLookup {
                            ancestors,
                            target: Some(node),
                            missing_parent: false,
                        });
                    }
                    Some(node) => current = node,
                    None => {
                        return Ok(DavPathLookup {
                            ancestors,
                            target: None,
                            missing_parent: !is_last,
                        });
                    }
                }
            }
            Ok(DavPathLookup {
                ancestors,
                target: None,
                missing_parent: false,
            })
        })
        .await
    }

    /// Keyset-paginated listing of direct children of `parent_id`, ordered by canonical
    /// NFC `name ASC` using the `UNIQUE (org_id, parent_id, name)` index (`O(log N)` seek,
    /// constant memory for 100k+ members).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_dav_children_page(
        &self,
        parent_id: &str,
        after_name: Option<&str>,
        limit: i64,
    ) -> Result<Vec<DavNode>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE parent_id = ",
            ]);
            sql.bind(Id(parent_id));
            if let Some(after) = after_name {
                sql.push_bind(" AND name > ", after);
            }
            sql.push_bind(" ORDER BY name ASC LIMIT ", limit.clamp(1, 1024));
            scope.all(sql).await
        })
        .await
    }

    /// Creates a new collection (plain `MKCOL` or RFC 5689 extended `MKCOL` with initial
    /// dead properties and optional `display_name`) in one atomic transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if parent is missing, [`StoreError::InvalidInput`]
    /// if parent is not a collection or the target name already exists,
    /// [`StoreError::DavPropsTooLarge`] if initial dead properties exceed 64 KiB, or
    /// [`StoreError::Database`].
    pub async fn create_dav_collection(
        &self,
        parent_id: &str,
        name: &str,
        created_by: &str,
        display_name: Option<&str>,
        dead_props: &[(&str, &str, &str)],
    ) -> Result<DavNode, StoreError> {
        let total_prop_bytes: usize = dead_props.iter().map(|(_, _, xml)| xml.len()).sum();
        if total_prop_bytes > DAV_MAX_PROPS_BYTES_PER_NODE {
            return Err(StoreError::DavPropsTooLarge {
                limit: DAV_MAX_PROPS_BYTES_PER_NODE,
            });
        }
        self.transaction(async |scope| {
            let locked = lock_dav_nodes_in_tx(scope, &[parent_id]).await?;
            let Some(parent) = locked.into_iter().next() else {
                return Err(StoreError::not_found("dav_parent"));
            };
            if parent.kind != DavNodeKind::Collection {
                return Err(StoreError::InvalidInput("parent is not a collection"));
            }
            let now = scope.now_millis();
            let id = new_id();
            let etag = new_id();
            let hidden = is_finder_metadata_chatter(name);
            let mut ins = scope.sql(
                "INSERT INTO dav_nodes \
                 (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
                  size, etag, content_type, display_name, is_metadata_hidden, created_by, \
                  created_at, updated_at) VALUES (",
            );
            ins.bind(Id(&id))
                .push_bind(", ", parent.root_kind.as_str())
                .push_bind(", ", OptId(parent.owner_id.as_deref().unwrap_or_default()))
                .push_bind(
                    ", ",
                    OptId(parent.workspace_id.as_deref().unwrap_or_default()),
                )
                .push_bind(", ", Id(parent_id))
                .push_bind(", ", name)
                .push(", 'collection', NULL, 0")
                .push_bind(", ", &etag)
                .push(", 'httpd/unix-directory'")
                .push_bind(", ", Param::OptText(display_name.map(str::to_owned)))
                .push_bind(", ", hidden)
                .push_bind(", ", OptId(created_by))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            if let Err(err) = scope.execute(ins).await {
                if is_unique_violation(&err) {
                    return Err(StoreError::InvalidInput("dav node already exists"));
                }
                return Err(err);
            }
            for &(ns, local, xml) in dead_props {
                let mut prop_ins = scope.sql(
                    "INSERT INTO dav_props (node_id, namespace, local_name, value_xml, updated_at) \
                     VALUES (",
                );
                prop_ins
                    .bind(Id(&id))
                    .push_bind(", ", ns)
                    .push_bind(", ", local)
                    .push_bind(", ", xml)
                    .push_bind(", ", Time(now))
                    .push(") ON CONFLICT (org_id, node_id, namespace, local_name) \
                           DO UPDATE SET value_xml = EXCLUDED.value_xml, updated_at = EXCLUDED.updated_at");
                scope.execute(prop_ins).await?;
            }
            let mut sel = scope.sql(["SELECT ", DAV_NODE_COLUMNS, " FROM dav_nodes WHERE id = "]);
            sel.bind(Id(&id));
            scope.first(sel).await?.ok_or(StoreError::NoRows)
        })
        .await
    }

    /// Deletes `node_id` (and every descendant if it is a collection), atomically
    /// decrementing every referenced blob's `ref_count` and releasing logical bytes from
    /// `org_storage.used_bytes`. Refuses deleting a root collection (`parent_id IS NULL`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`] (attempt to delete a
    /// root collection), or [`StoreError::Database`].
    pub async fn delete_dav_node(&self, node_id: &str) -> Result<DeleteDavOutcome, StoreError> {
        self.transaction(async |scope| {
            let tree = collect_subtree_in_tx(scope, node_id).await?;
            if tree.is_empty() {
                return Err(StoreError::not_found("dav_node"));
            }
            let node_ids: Vec<&str> = tree.iter().map(|n| n.id.as_str()).collect();
            let locked = lock_dav_nodes_in_tx(scope, &node_ids).await?;
            let Some(root) = locked.iter().find(|n| n.id == node_id) else {
                return Err(StoreError::not_found("dav_node"));
            };
            if root.parent_id.is_none() {
                return Err(StoreError::InvalidInput("cannot delete WebDAV root"));
            }
            // Re-collect after locking root to capture any newly inserted descendants.
            let full_tree = collect_subtree_in_tx(scope, node_id).await?;
            let blob_refs: Vec<(String, Option<String>)> = full_tree
                .iter()
                .filter_map(|n| n.blob_id.clone().map(|b| (b, None)))
                .collect();
            let freed_bytes: i64 = full_tree
                .iter()
                .filter(|n| n.kind == DavNodeKind::Resource)
                .map(|n| n.size)
                .fold(0_i64, i64::saturating_add);
            let deleted_nodes = u64::try_from(full_tree.len()).unwrap_or(u64::MAX);

            // Lock referenced blobs before deleting dav_nodes, then drop dav_nodes
            // (ON DELETE CASCADE removes descendants, dav_props, dav_locks), then apply
            // blob ref_count decrements so no FK remains when a 0-ref blob is deleted.
            let blob_id_strs: Vec<&str> = blob_refs.iter().map(|(id, _)| id.as_str()).collect();
            let locked_blobs = blobs::lock_blobs_in_tx(scope, &blob_id_strs).await?;

            let mut del = scope.sql("DELETE FROM dav_nodes WHERE id = ");
            del.bind(Id(node_id));
            scope.execute(del).await?;

            let deltas: Vec<(String, Option<String>, i64)> = blob_refs
                .into_iter()
                .map(|(id, org)| (id, org, -1))
                .collect();
            let zeroed_blob_paths = blobs::apply_locked_deltas_in_tx(scope, &locked_blobs, &deltas)
                .await?
                .unwrap_or_default();
            if freed_bytes > 0 {
                storage_quota::adjust_used_bytes_in_tx(scope, None, -freed_bytes).await?;
            }
            Ok(DeleteDavOutcome {
                deleted_nodes,
                freed_bytes,
                zeroed_blob_paths,
            })
        })
        .await
    }
}
