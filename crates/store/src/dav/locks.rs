//! RFC 4918 Class 2 write locks (`dav_locks`) with `Depth: 0 | infinity`, shared-lock
//! caps, indirect refresh, and atomic conflict checks.

use fvoci_model::dav::DavLockRecord;
use fvoci_model::new_id;

use crate::Store;
use crate::dav::nodes::lock_dav_nodes_in_tx;
use crate::dav::tree;
use crate::db::{Id, LockRank, Param, RowLock, Scope, Time};
use crate::error::StoreError;

macro_rules! lock_columns {
    () => {
        "token, node_id, owner_user_id, scope, depth, owner_xml, timeout_secs::bigint, \
         created_at, expires_at"
    };
}

const LOCK_COLUMNS: &str = lock_columns!();

/// The locks of a subtree (`tree::subtree_sql`) that have not expired by the time bound
/// after it.
const SUBTREE_LOCKS: &str = concat!(
    "SELECT ",
    lock_columns!(),
    " FROM dav_locks WHERE node_id IN (SELECT id FROM tree WHERE NOT in_cycle) \
     AND expires_at > "
);

/// Maximum active shared locks allowed on a single resource (matches `fvoci_webdav::MAX_SHARED_LOCKS`).
pub const MAX_SHARED_LOCKS_PER_NODE: usize = 64;

/// Inputs to acquire a new WebDAV write lock on an existing `dav_nodes` row.
#[derive(Debug, Clone, Copy)]
pub struct NewDavLock<'a> {
    /// Target `dav_nodes.id`.
    pub node_id: &'a str,
    /// Strict ancestor node IDs from the root down to the target's parent.
    pub ancestor_ids: &'a [&'a str],
    /// Owning user UUID.
    pub owner_user_id: &'a str,
    /// `"exclusive"` or `"shared"`.
    pub scope: &'a str,
    /// `"0"` or `"infinity"`.
    pub depth: &'a str,
    /// Optional canonical `<DAV:owner>` XML fragment (`<= 16 KiB`).
    pub owner_xml: Option<&'a str>,
    /// Granted timeout in seconds (`1..=86400`).
    pub timeout_secs: i32,
    /// Current timestamp (ms since Unix epoch).
    pub now: i64,
}

/// Outcome of attempting to create a new write lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DavLockOutcome {
    /// Lock granted: returns the created lock and all active locks covering the target.
    Acquired {
        /// Newly granted lock.
        created: DavLockRecord,
        /// All active locks on the target (for `<D:lockdiscovery>`).
        active_on_target: Vec<DavLockRecord>,
    },
    /// Conflicting lock on the target, an ancestor (`depth = 'infinity'`), or a descendant.
    Conflict {
        /// `node_id` of the conflicting lock's root (for `<D:no-conflicting-lock><D:href>`).
        conflicting_node_id: String,
    },
    /// Shared lock cap ([`MAX_SHARED_LOCKS_PER_NODE`]) reached on the target resource.
    TooManySharedLocks,
}

async fn covering_locks_in_tx(
    scope: &mut Scope<'_>,
    ancestor_ids: &[&str],
    target_id: &str,
    now: i64,
) -> Result<Vec<DavLockRecord>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        LOCK_COLUMNS,
        " FROM dav_locks WHERE expires_at > ",
    ]);
    sql.bind(Time(now))
        .push(" AND (node_id = ")
        .bind(Id(target_id));
    if !ancestor_ids.is_empty() {
        sql.push(" OR (depth = 'infinity' AND node_id IN (")
            .bind_list(ancestor_ids.iter().map(|id| Id(id)))
            .push("))");
    }
    sql.push(") ORDER BY created_at ASC, token ASC");
    scope.all(sql).await
}

async fn prune_expired_for_nodes_in_tx(
    scope: &mut Scope<'_>,
    node_ids: &[&str],
    now: i64,
) -> Result<(), StoreError> {
    if node_ids.is_empty() {
        return Ok(());
    }
    let mut del = scope.sql("DELETE FROM dav_locks WHERE expires_at <= ");
    del.bind(Time(now))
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
            let mut sql = scope.sql([
                "SELECT ",
                LOCK_COLUMNS,
                " FROM dav_locks WHERE expires_at > ",
            ]);
            sql.bind(Time(now)).push(" AND (");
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

/// The node of the first unexpired lock under `node_id` (not on it) that a new lock of
/// `req_scope` conflicts with: any, for an exclusive one; an exclusive one, for a shared.
/// Expired locks under it are dropped first. The tree is held.
async fn descendant_conflict_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    req_scope: &str,
    now: i64,
) -> Result<Option<String>, StoreError> {
    let mut prune = tree::subtree_sql(
        scope,
        &[node_id],
        "DELETE FROM dav_locks WHERE node_id IN (SELECT id FROM tree WHERE NOT in_cycle) \
         AND expires_at <= ",
    );
    prune.bind(Time(now));
    scope.execute(prune).await?;
    let mut sql = tree::subtree_sql(scope, &[node_id], SUBTREE_LOCKS);
    sql.bind(Time(now))
        .push_bind(" AND node_id <> ", Id(node_id))
        .push_bind(" AND (scope = 'exclusive' OR ", req_scope == "exclusive")
        .push(") ORDER BY created_at ASC, token ASC LIMIT 1");
    let found: Option<DavLockRecord> = scope.first(sql).await?;
    Ok(found.map(|lock| lock.node_id))
}

impl Store {
    /// Atomically acquires a new exclusive or shared write lock on `params.node_id`,
    /// checking ancestor `infinity` locks, target locks, descendant locks (for `Depth: infinity`),
    /// and the per-resource shared lock cap (`64`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `params.node_id` does not exist, or [`StoreError::Database`].
    pub async fn create_dav_lock(
        &self,
        params: NewDavLock<'_>,
    ) -> Result<DavLockOutcome, StoreError> {
        self.transaction(async |scope| {
            tree::lock_trees_in_tx(scope, &[params.node_id]).await?;
            let mut lock_node_ids: Vec<&str> = Vec::new();
            lock_node_ids.extend_from_slice(params.ancestor_ids);
            lock_node_ids.push(params.node_id);
            let locked = lock_dav_nodes_in_tx(scope, &lock_node_ids).await?;
            if !locked.iter().any(|n| n.id == params.node_id) {
                return Err(StoreError::not_found("dav_node"));
            }

            prune_expired_for_nodes_in_tx(scope, &lock_node_ids, params.now).await?;
            let covering =
                covering_locks_in_tx(scope, params.ancestor_ids, params.node_id, params.now)
                    .await?;
            if let Some(existing) = covering
                .iter()
                .find(|existing| params.scope == "exclusive" || existing.scope == "exclusive")
            {
                return Ok(DavLockOutcome::Conflict {
                    conflicting_node_id: existing.node_id.clone(),
                });
            }
            if params.depth == "infinity"
                && let Some(conflicting_node_id) =
                    descendant_conflict_in_tx(scope, params.node_id, params.scope, params.now)
                        .await?
            {
                return Ok(DavLockOutcome::Conflict {
                    conflicting_node_id,
                });
            }
            if covering.len() >= MAX_SHARED_LOCKS_PER_NODE {
                return Ok(DavLockOutcome::TooManySharedLocks);
            }

            let token = new_id();
            let expires_at = params
                .now
                .saturating_add(i64::from(params.timeout_secs).saturating_mul(1_000));
            let mut ins = scope.sql(
                "INSERT INTO dav_locks \
                 (token, node_id, owner_user_id, scope, depth, owner_xml, timeout_secs, \
                  created_at, expires_at) VALUES (",
            );
            ins.bind(Id(&token))
                .push_bind(", ", Id(params.node_id))
                .push_bind(", ", Id(params.owner_user_id))
                .push_bind(", ", params.scope)
                .push_bind(", ", params.depth)
                .push_bind(", ", Param::OptText(params.owner_xml.map(str::to_owned)))
                .push_bind(", ", i64::from(params.timeout_secs))
                .push_bind(", ", Time(params.now))
                .push_bind(", ", Time(expires_at))
                .push(")");
            scope.execute(ins).await?;

            let created = DavLockRecord {
                token,
                node_id: params.node_id.to_owned(),
                owner_user_id: params.owner_user_id.to_owned(),
                scope: params.scope.to_owned(),
                depth: params.depth.to_owned(),
                owner_xml: params.owner_xml.map(str::to_owned),
                timeout_secs: params.timeout_secs,
                created_at: params.now,
                expires_at,
            };
            let mut active_on_target = covering;
            active_on_target.push(created.clone());
            Ok(DavLockOutcome::Acquired {
                created,
                active_on_target,
            })
        })
        .await
    }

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
            let mut sel = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE token = "]);
            sel.bind(Id(token)).push_lock(scope.row_lock(
                LockRank::DavLock,
                token,
                RowLock::Update,
            ));
            let lock: Option<DavLockRecord> = match scope.first(sel).await {
                Ok(val) => val,
                Err(StoreError::InvalidId(_)) => return Ok(None),
                Err(err) => return Err(err),
            };
            let Some(mut lock) = lock else {
                return Ok(None);
            };
            if lock.expires_at <= now {
                let mut del = scope.sql("DELETE FROM dav_locks WHERE token = ");
                del.bind(Id(token));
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
            upd.bind(i64::from(timeout_secs))
                .push_bind(", expires_at = ", Time(next_expires))
                .push_bind(" WHERE token = ", Id(token));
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
            let mut sel = scope.sql(["SELECT ", LOCK_COLUMNS, " FROM dav_locks WHERE token = "]);
            sel.bind(Id(token)).push_lock(scope.row_lock(
                LockRank::DavLock,
                token,
                RowLock::Update,
            ));
            let lock: Option<DavLockRecord> = match scope.first(sel).await {
                Ok(val) => val,
                Err(StoreError::InvalidId(_)) => return Ok(false),
                Err(err) => return Err(err),
            };
            let Some(lock) = lock else {
                return Ok(false);
            };
            if lock.expires_at <= now {
                let mut del = scope.sql("DELETE FROM dav_locks WHERE token = ");
                del.bind(Id(token));
                scope.execute(del).await?;
                return Ok(false);
            }
            let covers = lock.node_id == target_id
                || (lock.depth == "infinity" && ancestor_ids.iter().any(|&a| a == lock.node_id));
            if !covers {
                return Ok(false);
            }
            let mut del = scope.sql("DELETE FROM dav_locks WHERE token = ");
            del.bind(Id(token));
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
                     SELECT id, parent_id FROM dav_nodes WHERE id = "]);
            sql.bind(Id(parent_id))
                .push(
                    " UNION ALL \
                      SELECT n.id, n.parent_id FROM dav_nodes AS n \
                      JOIN anc AS a ON n.id = a.parent_id\
                 ) SELECT ",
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
