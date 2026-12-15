//! Soft-deleted WebDAV Trash operations: listing top-level trashed files/folders,
//! restoring with parent-live and name-uniqueness validation, manual permanent delete,
//! emptying Trash, and entitlement-driven automatic retention purge.

use std::collections::BTreeMap;

use fvoci_model::DeletedDavItem;
use fvoci_model::dav::{DavNode, DavNodeKind};

use crate::Store;
use crate::blocks::Paging;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::{DeleteDavOutcome, find_child_in_tx, is_unique_violation};
use crate::dav::tree;
use crate::db::{Id, LockRank, RowLock, Scope, Sql};
use crate::entitlements::TrashCutoff;
use crate::error::StoreError;

/// Most nodes one statement of Empty Trash names, well under PostgreSQL's 65,535 bound
/// values.
const TRASH_BATCH: usize = 10_000;

/// Which WebDAV root(s) a Trash operation targets within the handle's organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DavTrashTarget<'a> {
    /// A workspace's WebDAV drive, optionally also covering one member's personal drive
    /// of the organization: the administrator's own, whose Trash this is.
    Workspace {
        /// Workspace identifier.
        workspace_id: &'a str,
        /// When `Some(user_id)`, also covers the owner's personal DAV root in this org.
        also_personal_of: Option<&'a str>,
    },
    /// A member's private personal WebDAV drive inside the organization.
    Personal(&'a str),
}

/// Outcome of restoring a soft-deleted WebDAV node from Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavRestoreOutcome {
    /// Restored cleanly.
    Restored(Box<DavNode>),
    /// No matching trashed node was found in the requested target scope.
    NotFound,
    /// The node's parent folder is still in Trash; restore the parent first.
    ParentInTrash,
    /// A live sibling with the same canonical name already exists in the parent folder.
    NameConflict,
}

fn push_target_predicate(sql: &mut Sql, alias: &'static str, target: DavTrashTarget<'_>) {
    match target {
        DavTrashTarget::Personal(owner_id) => {
            sql.push([alias, ".root_kind = 'personal' AND ", alias, ".owner_id = "])
                .bind(Id(owner_id));
        }
        DavTrashTarget::Workspace {
            workspace_id,
            also_personal_of: None,
        } => {
            sql.push([
                alias,
                ".root_kind = 'workspace' AND ",
                alias,
                ".workspace_id = ",
            ])
            .bind(Id(workspace_id));
        }
        DavTrashTarget::Workspace {
            workspace_id,
            also_personal_of: Some(owner_id),
        } => {
            sql.push([
                "((",
                alias,
                ".root_kind = 'workspace' AND ",
                alias,
                ".workspace_id = ",
            ])
            .bind(Id(workspace_id))
            .push([
                ") OR (",
                alias,
                ".root_kind = 'personal' AND ",
                alias,
                ".owner_id = ",
            ])
            .bind(Id(owner_id))
            .push("))");
        }
    }
}

/// Locks the root collection(s) matching `target` (`LockRank::DavTree`) and returns their IDs.
async fn lock_target_roots_in_tx(
    scope: &mut Scope<'_>,
    target: DavTrashTarget<'_>,
) -> Result<Vec<String>, StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql("SELECT id FROM dav_nodes WHERE org_id = ");
    sql.bind(org.clone()).push(" AND parent_id IS NULL AND ");
    push_target_predicate(&mut sql, "dav_nodes", target);
    sql.push(" ORDER BY id");
    let root_ids: Vec<String> = scope.all(sql).await?;
    if root_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut lock_sql = scope.sql("SELECT id FROM dav_nodes WHERE org_id = ");
    lock_sql
        .bind(org)
        .push(" AND id IN (")
        .bind_list(root_ids.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(
            LockRank::DavTree,
            root_ids.iter().map(String::as_str),
            RowLock::Update,
        ));
    scope.all(lock_sql).await
}

/// Locks and deletes every WebDAV tree root (`parent_id IS NULL`) in the scope's
/// organization in ascending [`LockRank::DavTree`] order, returning blob deltas and
/// freed logical bytes for the caller's single `Blob -> OrgStorage` pass.
pub(crate) async fn take_organization_trees_in_tx(
    scope: &mut Scope<'_>,
) -> Result<(tree::BlobDeltas, i64), StoreError> {
    let sql = scope.sql("SELECT id FROM dav_nodes WHERE parent_id IS NULL ORDER BY id");
    let root_ids: Vec<String> = scope.all(sql).await?;
    if root_ids.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let mut lock_sql = scope.sql("SELECT id FROM dav_nodes WHERE id IN (");
    lock_sql
        .bind_list(root_ids.iter().map(|id| Id(id)))
        .push(") ORDER BY id")
        .push_lock(scope.rows_lock(
            LockRank::DavTree,
            root_ids.iter().map(String::as_str),
            RowLock::Update,
        ));
    let locked: Vec<String> = scope.all(lock_sql).await?;
    if locked.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let refs: Vec<&str> = locked.iter().map(String::as_str).collect();
    let held = tree::held_by_subtrees_in_tx(scope, &refs).await?;
    let mut del = scope.sql("DELETE FROM dav_nodes WHERE id IN (");
    del.bind_list(refs.iter().map(|id| Id(id))).push(")");
    scope.execute(del).await?;
    Ok(tree::dropping(&held))
}

/// Permanently removes all trashed WebDAV nodes matching `target` under `LockRank::DavTree`
/// and returns `(deleted_nodes, blob_deltas, freed_bytes)` so the caller can merge them
/// into a single `LockRank::Blob -> LockRank::OrgStorage` pass.
pub(crate) async fn take_dav_trash_in_tx(
    scope: &mut Scope<'_>,
    target: DavTrashTarget<'_>,
) -> Result<(u64, tree::BlobDeltas, i64), StoreError> {
    let locked_roots = lock_target_roots_in_tx(scope, target).await?;
    if locked_roots.is_empty() {
        return Ok((0, Vec::new(), 0));
    }
    let org = scope.org()?;
    let mut top_sql = scope.sql(
        "SELECT n.id FROM dav_nodes AS n \
         JOIN dav_nodes AS p ON p.org_id = n.org_id AND p.id = n.parent_id \
         WHERE n.org_id = ",
    );
    top_sql
        .bind(org.clone())
        .push(" AND n.deleted_at IS NOT NULL AND p.deleted_at IS NULL AND ");
    push_target_predicate(&mut top_sql, "n", target);
    top_sql.push(" ORDER BY n.id");
    let top_ids: Vec<String> = scope.all(top_sql).await?;
    if top_ids.is_empty() {
        return Ok((0, Vec::new(), 0));
    }
    let refs: Vec<&str> = top_ids.iter().map(String::as_str).collect();
    // A statement binds at most 65,535 values: the nodes go in batches, whose references
    // the caller lets go of in one pass (`apply_locked_deltas_in_tx` sums them by blob).
    let mut held = Vec::new();
    for batch in refs.chunks(TRASH_BATCH) {
        held.extend(tree::held_by_subtrees_in_tx(scope, batch).await?);
        let mut del = scope.sql("DELETE FROM dav_nodes WHERE org_id = ");
        del.bind(org.clone())
            .push(" AND id IN (")
            .bind_list(batch.iter().map(|id| Id(id)))
            .push(")");
        scope.execute(del).await?;
    }
    let (deltas, bytes) = tree::dropping(&held);
    let count = u64::try_from(tree::node_count(&held)).unwrap_or(0);
    Ok((count, deltas, bytes))
}

impl Store {
    /// Lists top-level soft-deleted WebDAV nodes in `target`, newest deleted first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::Corrupt`] on failure.
    pub async fn list_deleted_dav_nodes(
        &self,
        target: DavTrashTarget<'_>,
        paging: Option<Paging>,
    ) -> Result<Vec<DeletedDavItem>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "WITH top AS (\
                   SELECT n.org_id, n.id, n.name, n.kind, n.deleted_at, n.deleted_by, \
                          n.deletion_id, (p.deleted_at IS NOT NULL) AS parent_deleted \
                   FROM dav_nodes AS n \
                   JOIN dav_nodes AS p ON p.org_id = n.org_id AND p.id = n.parent_id \
                   WHERE n.org_id = ",
            );
            sql.bind(scope.org()?).push(
                " AND n.deleted_at IS NOT NULL AND NOT n.is_metadata_hidden \
                      AND (p.deleted_at IS NULL OR p.deletion_id IS DISTINCT FROM n.deletion_id) \
                      AND ",
            );
            push_target_predicate(&mut sql, "n", target);
            sql.push(" ORDER BY n.deleted_at DESC, n.id DESC");
            if let Some(page) = paging {
                sql.push_bind(" LIMIT ", i64::from(page.per_page.get()))
                    .push_bind(" OFFSET ", page.offset());
            }
            sql.push(
                ") SELECT top.id, top.name, top.kind, top.deleted_at, top.deleted_by, \
                          top.parent_deleted, agg.below, agg.bytes \
                   FROM top \
                   CROSS JOIN LATERAL (\
                     SELECT COALESCE(count(*) - 1, 0)::bigint AS below, \
                            COALESCE(sum(d.size), 0)::bigint AS bytes \
                     FROM dav_nodes AS d \
                     WHERE d.org_id = top.org_id AND d.deletion_id = top.deletion_id\
                   ) AS agg \
                   ORDER BY top.deleted_at DESC, top.id DESC",
            );
            let rows = scope.fetch_all(sql).await?;
            let mut items = Vec::with_capacity(rows.len());
            for row in &rows {
                let kind_str = row.text(2)?;
                let kind: DavNodeKind = kind_str.parse().map_err(|_| StoreError::Corrupt {
                    column: "kind",
                    reason: format!("unknown dav kind {kind_str:?}"),
                })?;
                let below = u64::try_from(row.int(6)?.max(0)).unwrap_or(0);
                items.push(DeletedDavItem {
                    id: row.id(0)?,
                    name: row.text(1)?,
                    kind,
                    size: row.int(7)?,
                    below,
                    deleted_at: row.time(3)?,
                    deleted_by: row.opt_id(4)?.unwrap_or_default(),
                    parent_deleted: row.bool(5)?,
                });
            }
            Ok(items)
        })
        .await
    }

    /// Restores a soft-deleted WebDAV node and all descendants sharing its `deletion_id`,
    /// validating that the parent folder is live and no live sibling shares the same name.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn restore_deleted_dav_node(
        &self,
        target: DavTrashTarget<'_>,
        node_id: &str,
    ) -> Result<DavRestoreOutcome, StoreError> {
        if !fvoci_model::is_id(node_id) {
            return Ok(DavRestoreOutcome::NotFound);
        }
        self.transaction(async |scope| {
            match tree::lock_trees_any_in_tx(scope, &[node_id]).await {
                Ok(_) => {}
                Err(err) if err.is_not_found() => return Ok(DavRestoreOutcome::NotFound),
                Err(err) => return Err(err),
            }
            let org = scope.org()?;
            let mut sel = scope.sql(
                "SELECT n.parent_id, n.name, n.deletion_id, p.deleted_at \
                 FROM dav_nodes AS n \
                 JOIN dav_nodes AS p ON p.org_id = n.org_id AND p.id = n.parent_id \
                 WHERE n.org_id = ",
            );
            sel.bind(org.clone())
                .push_bind(" AND n.id = ", Id(node_id))
                .push(" AND n.deleted_at IS NOT NULL AND ");
            push_target_predicate(&mut sel, "n", target);
            let Some(row) = scope.fetch_optional(sel).await? else {
                return Ok(DavRestoreOutcome::NotFound);
            };
            let parent_id = row.id(0)?;
            let name = row.text(1)?;
            let deletion_id = row.id(2)?;
            if row.opt_time(3)?.is_some() {
                return Ok(DavRestoreOutcome::ParentInTrash);
            }
            if find_child_in_tx(scope, &parent_id, &name).await?.is_some() {
                return Ok(DavRestoreOutcome::NameConflict);
            }
            // Each node comes back as it was deleted: its content, its etag and the
            // modification time clients read (`updated_at`) are those it had.
            let mut upd = tree::subtree_sql(
                scope,
                &[node_id],
                "UPDATE dav_nodes SET deleted_at = NULL, deleted_by = NULL, deletion_id = NULL \
                 WHERE org_id = ",
            );
            upd.bind(org.clone())
                .push_bind(" AND deletion_id = ", Id(&deletion_id))
                .push(" AND id IN (SELECT id FROM tree WHERE NOT in_cycle)");
            if let Err(err) = scope.execute(upd).await {
                if is_unique_violation(&err) {
                    return Ok(DavRestoreOutcome::NameConflict);
                }
                return Err(err);
            }
            crate::embeddings::upkeep::requeue_dav_subtree_pages(scope, node_id).await?;
            let now = scope.now_millis();
            crate::paper::pages::requeue_dav_subtree_ingest_jobs(scope, node_id, now).await?;
            let mut read = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE org_id = ",
            ]);
            read.bind(org)
                .push_bind(" AND deleted_at IS NULL AND id = ", Id(node_id));
            let node: DavNode = scope.first(read).await?.ok_or(StoreError::NoRows)?;
            Ok(DavRestoreOutcome::Restored(Box::new(node)))
        })
        .await
    }

    /// Permanently purges one soft-deleted WebDAV node (and all descendants under it),
    /// decrementing blob `ref_count` under `FOR UPDATE` and returning `zeroed_blob_paths`
    /// for post-commit object deletion.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn purge_deleted_dav_node(
        &self,
        target: DavTrashTarget<'_>,
        node_id: &str,
    ) -> Result<Option<DeleteDavOutcome>, StoreError> {
        if !fvoci_model::is_id(node_id) {
            return Ok(None);
        }
        self.transaction(async |scope| {
            match tree::lock_trees_any_in_tx(scope, &[node_id]).await {
                Ok(_) => {}
                Err(err) if err.is_not_found() => return Ok(None),
                Err(err) => return Err(err),
            }
            let mut check = scope.sql("SELECT 1 FROM dav_nodes WHERE org_id = ");
            check
                .bind(scope.org()?)
                .push_bind(" AND deleted_at IS NOT NULL AND id = ", Id(node_id))
                .push(" AND ");
            push_target_predicate(&mut check, "dav_nodes", target);
            if !scope.exists(check).await? {
                return Ok(None);
            }
            let out = tree::release_subtree_in_tx(scope, node_id).await?;
            Ok(Some(out))
        })
        .await
    }

    /// Permanently purges up to `batch_limit` expired soft-deleted WebDAV nodes across all
    /// organizations using each organization's resolved `trash_retention_days` (`TrashCutoff`).
    /// Must be invoked on a `Tenant::System` store handle.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn purge_dav_trash_due(
        &self,
        now: i64,
        default_retention_millis: i64,
        batch_limit: i64,
    ) -> Result<DeleteDavOutcome, StoreError> {
        let cutoff = TrashCutoff::observe(self, now, default_retention_millis).await?;
        let limit = batch_limit.clamp(1, 500);
        let candidates: Vec<(String, String)> = self
            .with_conn(async |scope| {
                let mut sql = scope.sql(
                    "SELECT n.org_id, n.id FROM dav_nodes AS n \
                     JOIN dav_nodes AS p ON p.org_id = n.org_id AND p.id = n.parent_id \
                     LEFT JOIN workspaces AS w ON w.org_id = n.org_id AND w.id = n.workspace_id \
                     WHERE n.deleted_at IS NOT NULL \
                       AND (n.workspace_id IS NULL OR w.deleted_at IS NULL) AND ",
                );
                cutoff.push_expired(&mut sql, "n.org_id", "n.deleted_at");
                sql.push(" AND (p.deleted_at IS NULL OR NOT (");
                cutoff.push_expired(&mut sql, "p.org_id", "p.deleted_at");
                sql.push_bind(")) ORDER BY n.deleted_at ASC, n.id ASC LIMIT ", limit);
                let mut out = Vec::new();
                for row in scope.fetch_all(sql).await? {
                    out.push((row.id(0)?, row.id(1)?));
                }
                Ok(out)
            })
            .await?;

        let mut by_org: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (org_id, node_id) in candidates {
            by_org.entry(org_id).or_default().push(node_id);
        }
        let mut total = DeleteDavOutcome {
            deleted_nodes: 0,
            freed_bytes: 0,
            zeroed_blob_paths: Vec::new(),
        };
        for (org_id, node_ids) in by_org {
            let org_store = self.for_org(&org_id)?;
            for node_id in &node_ids {
                let outcome = org_store
                    .transaction(async |scope| {
                        match tree::lock_trees_any_in_tx(scope, &[node_id]).await {
                            Ok(_) => {}
                            Err(err) if err.is_not_found() => return Ok(None),
                            Err(err) => return Err(err),
                        }
                        let mut still = scope.sql("SELECT 1 FROM dav_nodes WHERE org_id = ");
                        still
                            .bind(scope.org()?)
                            .push_bind(" AND deleted_at IS NOT NULL AND id = ", Id(node_id))
                            .push(" AND ");
                        cutoff.push_expired(&mut still, "dav_nodes.org_id", "dav_nodes.deleted_at");
                        if !scope.exists(still).await? {
                            return Ok(None);
                        }
                        Ok(Some(tree::release_subtree_in_tx(scope, node_id).await?))
                    })
                    .await?;
                if let Some(out) = outcome {
                    total.deleted_nodes += out.deleted_nodes;
                    total.freed_bytes += out.freed_bytes;
                    total.zeroed_blob_paths.extend(out.zeroed_blob_paths);
                }
            }
        }
        Ok(total)
    }
}
