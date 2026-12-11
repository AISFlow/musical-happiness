//! WebDAV tree node queries, root creation, keyset pagination, `MKCOL`, and `DELETE`.

use std::collections::BTreeSet;

use fvoci_model::dav::{
    DAV_MAX_PROPS_BYTES_PER_NODE, DavNode, DavNodeKind, DavRootKind, DavWriteGuard,
    is_finder_metadata_chatter,
};
use fvoci_model::new_id;

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::{guard, tree};
use crate::db::{FromRow, Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;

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
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push(" AND deleted_at IS NULL AND id IN (")
        .bind_list(unique.iter().map(|id| Id(id)))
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
        " FROM dav_nodes WHERE org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push_bind(" AND deleted_at IS NULL AND parent_id = ", Id(parent_id))
        .push_bind(" AND name = ", name);
    scope.first(sql).await
}

/// Returns `true` if `sqlx::Error` is a PostgreSQL unique violation (`23505`).
pub(crate) fn is_unique_violation(err: &StoreError) -> bool {
    matches!(
        err,
        StoreError::Database(sqlx::Error::Database(db)) if db.is_unique_violation()
    )
}

/// The root collection of `root_kind` for `owner_or_ws_id` in the scope's organization.
pub(crate) async fn find_root_in_tx(
    scope: &mut Scope<'_>,
    root_kind: DavRootKind,
    owner_or_ws_id: &str,
) -> Result<Option<DavNode>, StoreError> {
    let col = match root_kind {
        DavRootKind::Personal => "owner_id",
        DavRootKind::Workspace => "workspace_id",
    };
    let mut sel = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE org_id = ",
    ]);
    sel.bind(scope.org()?)
        .push_bind(
            " AND parent_id IS NULL AND root_kind = ",
            root_kind.as_str(),
        )
        .push([" AND ", col, " = "])
        .bind(Id(owner_or_ws_id));
    scope.first(sel).await
}

pub(crate) async fn insert_collection_in_tx(
    scope: &mut Scope<'_>,
    root_kind: DavRootKind,
    owner_id: Option<&str>,
    workspace_id: Option<&str>,
    parent_id: Option<&str>,
    name: &str,
    actor_id: &str,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let (id, etag) = (new_id(), new_id());
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, \
          size, etag, content_type, is_metadata_hidden, created_by, created_at, \
          updated_at) VALUES (",
    );
    ins.bind(Id(&id))
        .push_bind(", ", root_kind.as_str())
        .push_bind(", ", OptId(owner_id.unwrap_or_default()))
        .push_bind(", ", OptId(workspace_id.unwrap_or_default()))
        .push_bind(", ", OptId(parent_id.unwrap_or_default()))
        .push_bind(", ", name)
        .push(", 'collection', NULL, 0")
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
    Ok(())
}

pub(crate) async fn ensure_personal_root_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(root) = find_root_in_tx(scope, DavRootKind::Personal, owner_id).await? {
        return Ok(root);
    }
    let mut member = scope.sql("SELECT 1 FROM organization_members WHERE org_id = ");
    member
        .bind(scope.org()?)
        .push_bind(" AND user_id = ", Id(owner_id));
    if !crate::users::hold_in_use(scope, owner_id).await? || !scope.exists(member).await? {
        return Err(StoreError::not_found("organization_member"));
    }
    insert_collection_in_tx(
        scope,
        DavRootKind::Personal,
        Some(owner_id),
        None,
        None,
        "",
        owner_id,
    )
    .await?;
    find_root_in_tx(scope, DavRootKind::Personal, owner_id)
        .await?
        .ok_or(StoreError::NoRows)
}

pub(crate) async fn ensure_workspace_root_in_tx(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    actor_id: &str,
) -> Result<DavNode, StoreError> {
    if let Some(root) = find_root_in_tx(scope, DavRootKind::Workspace, workspace_id).await? {
        return Ok(root);
    }
    insert_collection_in_tx(
        scope,
        DavRootKind::Workspace,
        None,
        Some(workspace_id),
        None,
        "",
        actor_id,
    )
    .await?;
    find_root_in_tx(scope, DavRootKind::Workspace, workspace_id)
        .await?
        .ok_or(StoreError::NoRows)
}

impl Store {
    /// Lazily materializes and returns the member's private personal root collection in
    /// the handle's scoped organization. One that is there is read, and held by nothing:
    /// a change of it holds its tree, behind a leaving that takes it away. One is made
    /// with the account's row held as a member's leaving holds it (`leave_organization`)
    /// and the membership read under it: a request that began before its owner left
    /// makes no drive after that drive is gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for an account that is no member of the
    /// organization (any more), [`StoreError::NoOrganization`] or [`StoreError::Database`].
    pub async fn ensure_personal_root(&self, owner_id: &str) -> Result<DavNode, StoreError> {
        self.transaction(async |scope| ensure_personal_root_in_tx(scope, owner_id).await)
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
            ensure_workspace_root_in_tx(scope, workspace_id, actor_id).await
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
            let mut sql = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE org_id = ",
            ]);
            sql.bind(scope.org()?)
                .push_bind(" AND deleted_at IS NULL AND id = ", Id(node_id));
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
            let mut root_sql = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE org_id = ",
            ]);
            root_sql
                .bind(scope.org()?)
                .push_bind(" AND id = ", Id(root_id));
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
                " FROM dav_nodes WHERE org_id = ",
            ]);
            sql.bind(scope.org()?)
                .push_bind(" AND deleted_at IS NULL AND parent_id = ", Id(parent_id));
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
        guard: &DavWriteGuard<'_>,
    ) -> Result<DavNode, StoreError> {
        let total_prop_bytes: usize = dead_props.iter().map(|(_, _, xml)| xml.len()).sum();
        if total_prop_bytes > DAV_MAX_PROPS_BYTES_PER_NODE {
            return Err(StoreError::DavPropsTooLarge {
                limit: DAV_MAX_PROPS_BYTES_PER_NODE,
            });
        }
        self.transaction(async |scope| {
            tree::lock_trees_in_tx(scope, &[parent_id]).await?;
            guard::check_in_tx(scope, guard).await?;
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
            let mut sel = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE org_id = ",
            ]);
            sel.bind(scope.org()?).push_bind(" AND id = ", Id(&id));
            scope.first(sel).await?.ok_or(StoreError::NoRows)
        })
        .await
    }

    /// Soft-deletes `node_id` and its live descendants into Trash with the tree held:
    /// sets `deleted_at`, `deleted_by`, and a shared `deletion_id`, removes their write
    /// locks, and keeps blob references and `org_storage.used_bytes` counted until
    /// permanent purge. Refuses deleting a root collection (`parent_id IS NULL`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::InvalidInput`] (attempt to delete a
    /// root collection), or [`StoreError::Database`].
    pub async fn delete_dav_node(
        &self,
        node_id: &str,
        deleted_by: &str,
        guard: &DavWriteGuard<'_>,
    ) -> Result<DeleteDavOutcome, StoreError> {
        self.transaction(async |scope| {
            let roots = tree::lock_trees_in_tx(scope, &[node_id]).await?;
            guard::check_in_tx(scope, guard).await?;
            if roots.iter().any(|root| root.id == node_id) {
                return Err(StoreError::InvalidInput("cannot delete WebDAV root"));
            }
            tree::soft_delete_subtree_in_tx(scope, node_id, deleted_by).await
        })
        .await
    }
}
