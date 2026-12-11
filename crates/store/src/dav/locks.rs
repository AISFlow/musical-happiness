//! RFC 4918 Class 2 write locks (`dav_locks`) with `Depth: 0 | infinity`, shared-lock
//! caps, indirect refresh, and atomic conflict checks.

use fvoci_model::dav::DavLockRecord;

use crate::Store;
use crate::dav::tree;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::StoreError;

macro_rules! lock_columns {
    () => {
        "token, node_id, owner_user_id, scope, depth, owner_xml, timeout_secs::bigint, \
         created_at, expires_at"
    };
}

pub(crate) const LOCK_COLUMNS: &str = lock_columns!();

/// The locks of a subtree (`tree::subtree_sql`) that have not expired by the time bound
/// after it.
pub(crate) const SUBTREE_LOCKS: &str = concat!(
    "SELECT ",
    lock_columns!(),
    " FROM dav_locks WHERE (org_id, node_id) IN (SELECT org_id, id FROM tree WHERE NOT in_cycle) \
     AND expires_at > "
);

pub(crate) async fn covering_locks_in_tx(
    scope: &mut Scope<'_>,
    ancestor_ids: &[&str],
    target_id: &str,
    now: i64,
) -> Result<Vec<DavLockRecord>, StoreError> {
    let mut sql = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE org_id = "]);
    sql.bind(scope.org()?)
        .push_bind(" AND expires_at > ", Time(now))
        .push_bind(" AND (node_id = ", Id(target_id));
    if !ancestor_ids.is_empty() {
        sql.push(" OR (depth = 'infinity' AND node_id IN (")
            .bind_list(ancestor_ids.iter().map(|id| Id(id)))
            .push("))");
    }
    sql.push(") ORDER BY created_at ASC, token ASC");
    scope.all(sql).await
}

pub(crate) async fn prune_expired_for_nodes_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
    now: i64,
) -> Result<(), StoreError> {
    if node_ids.is_empty() {
        return Ok(());
    }
    let mut del = scope.sql("DELETE FROM dav_locks WHERE org_id = ");
    del.bind(scope.org()?)
        .push_bind(" AND expires_at <= ", Time(now))
        .push(" AND node_id IN (")
        .bind_list(node_ids.iter().map(|id| Id(id)))
        .push(")");
    scope.execute(del).await?;
    Ok(())
}

impl Store {
    /// Lists every unexpired lock covering `target_id` (locks directly on `target_id` plus
    /// `Depth: infinity` locks on any strict ancestor in `ancestor_ids`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_covering_dav_locks(
        &self,
        ancestor_ids: &[&str],
        target_id: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, StoreError> {
        self.with_conn(async |scope| {
            covering_locks_in_tx(scope, ancestor_ids, target_id, now).await
        })
        .await
    }

    /// Lists every unexpired lock on `node_id` or any descendant of `node_id` (for
    /// `DELETE`, `MOVE`, and `COPY` destination lock checks).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_subtree_dav_locks(
        &self,
        node_id: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = tree::subtree_sql(scope, &[node_id], SUBTREE_LOCKS);
            sql.bind(Time(now))
                .push(" ORDER BY created_at ASC, token ASC");
            scope.all(sql).await
        })
        .await
    }

    /// Batch-loads unexpired locks on `node_ids` plus any `Depth: infinity` locks on
    /// `ancestor_ids` (used when streaming `PROPFIND` pages).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_active_locks_for_page(
        &self,
        ancestor_ids: &[&str],
        node_ids: &[&str],
        now: i64,
    ) -> Result<Vec<DavLockRecord>, StoreError> {
        if ancestor_ids.is_empty() && node_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE org_id = "]);
            sql.bind(scope.org()?)
                .push_bind(" AND expires_at > ", Time(now))
                .push(" AND (");
            let mut need_or = false;
            if !node_ids.is_empty() {
                sql.push("node_id IN (")
                    .bind_list(node_ids.iter().map(|id| Id(id)))
                    .push(")");
                need_or = true;
            }
            if !ancestor_ids.is_empty() {
                if need_or {
                    sql.push(" OR ");
                }
                sql.push("(depth = 'infinity' AND node_id IN (")
                    .bind_list(ancestor_ids.iter().map(|id| Id(id)))
                    .push("))");
            }
            sql.push(") ORDER BY created_at ASC, token ASC");
            scope.all(sql).await
        })
        .await
    }
}

impl Store {
    /// Refreshes an existing unexpired lock identified by `token` if it covers `target_id`
    /// directly or indirectly via a `Depth: infinity` lock on any ancestor in `ancestor_ids`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn refresh_dav_lock(
        &self,
        token: &str,
        ancestor_ids: &[&str],
        target_id: &str,
        timeout_secs: i32,
        now: i64,
    ) -> Result<Option<DavLockRecord>, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sel = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE org_id = "]);
            sel.bind(org.clone())
                .push_bind(" AND token = ", Id(token))
                .push_lock(scope.row_lock(LockRank::DavLock, token, RowLock::Update));
            let lock: Option<DavLockRecord> = match scope.first(sel).await {
                Ok(val) => val,
                Err(StoreError::InvalidId(_)) => return Ok(None),
                Err(err) => return Err(err),
            };
            let Some(mut lock) = lock else {
                return Ok(None);
            };
            if lock.expires_at <= now {
                let mut del = scope.sql("DELETE FROM dav_locks WHERE org_id = ");
                del.bind(org).push_bind(" AND token = ", Id(token));
                scope.execute(del).await?;
                return Ok(None);
            }
            let covers = lock.node_id == target_id
                || (lock.depth == "infinity" && ancestor_ids.iter().any(|&a| a == lock.node_id));
            if !covers {
                return Ok(None);
            }
            let next_expires = now.saturating_add(i64::from(timeout_secs).saturating_mul(1_000));
            let mut upd = scope.sql("UPDATE dav_locks SET timeout_secs = ");
            upd.bind(timeout_secs)
                .push_bind(", expires_at = ", Time(next_expires))
                .push_bind(" WHERE org_id = ", org)
                .push_bind(" AND token = ", Id(token));
            scope.execute(upd).await?;
            lock.timeout_secs = timeout_secs;
            lock.expires_at = next_expires;
            Ok(Some(lock))
        })
        .await
    }

    /// Removes an unexpired lock matching `token` if it covers `target_id` directly or via
    /// an ancestor `Depth: infinity` lock. Returns `false` if no matching covering lock exists
    /// (caller answers `409 Conflict` with `<D:lock-token-matches-request-uri/>`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn unlock_dav_lock(
        &self,
        token: &str,
        ancestor_ids: &[&str],
        target_id: &str,
        now: i64,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let org = scope.org()?;
            let mut sel = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE org_id = "]);
            sel.bind(org.clone())
                .push_bind(" AND token = ", Id(token))
                .push_lock(scope.row_lock(LockRank::DavLock, token, RowLock::Update));
            let lock: Option<DavLockRecord> = match scope.first(sel).await {
                Ok(val) => val,
                Err(StoreError::InvalidId(_)) => return Ok(false),
                Err(err) => return Err(err),
            };
            let Some(lock) = lock else {
                return Ok(false);
            };
            if lock.expires_at <= now {
                let mut del = scope.sql("DELETE FROM dav_locks WHERE org_id = ");
                del.bind(org).push_bind(" AND token = ", Id(token));
                scope.execute(del).await?;
                return Ok(false);
            }
            let covers = lock.node_id == target_id
                || (lock.depth == "infinity" && ancestor_ids.iter().any(|&a| a == lock.node_id));
            if !covers {
                return Ok(false);
            }
            let mut del = scope.sql("DELETE FROM dav_locks WHERE org_id = ");
            del.bind(org).push_bind(" AND token = ", Id(token));
            scope.execute(del).await?;
            Ok(true)
        })
        .await
    }

    /// Lists all active locks that would block writing `(parent_id, name)` (used by TUS
    /// completion when only `(parent_id, name)` is stored on the upload row): if the child
    /// exists, returns its covering locks (direct + `Depth: infinity` on `parent_id` and
    /// ancestors); if unmapped, returns locks covering `parent_id` (including `Depth: 0` on
    /// `parent_id`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_locks_blocking_dav_target(
        &self,
        parent_id: &str,
        name: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, StoreError> {
        self.with_conn(async |scope| {
            let child = crate::dav::nodes::find_child_in_tx(scope, parent_id, name).await?;
            let mut sql = scope.sql(["WITH RECURSIVE anc(id, parent_id) AS (\
                     SELECT id, parent_id FROM dav_nodes WHERE deleted_at IS NULL AND id = "]);
            sql.bind(Id(parent_id))
                .push(
                    " UNION ALL \
                      SELECT n.id, n.parent_id FROM dav_nodes AS n \
                      JOIN anc AS a ON n.id = a.parent_id WHERE n.deleted_at IS NULL\
                 ) CYCLE id SET in_cycle USING walked SELECT ",
                )
                .push(LOCK_COLUMNS)
                .push(" FROM dav_locks WHERE expires_at > ")
                .bind(Time(now))
                .push(" AND (");
            if let Some(node) = child {
                sql.push("node_id = ")
                    .bind(Id(&node.id))
                    .push(" OR (depth = 'infinity' AND node_id IN (SELECT id FROM anc))");
            } else {
                sql.push("node_id = ")
                    .bind(Id(parent_id))
                    .push(" OR (depth = 'infinity' AND node_id IN (SELECT id FROM anc))");
            }
            sql.push(") ORDER BY created_at ASC, token ASC");
            scope.all(sql).await
        })
        .await
    }
}
