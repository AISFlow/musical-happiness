//! Taking a new RFC 4918 write lock, on a node or on an unmapped URL (§7.3), in one
//! transaction with the tree held: the conflicts are checked, the empty resource of an
//! unmapped URL is made, and the lock is recorded, or nothing is.

use fvoci_model::dav::{DavLockRecord, DavNode, DavWriteGuard};
use fvoci_model::new_id;

use crate::Store;
use crate::dav::guard::{self, ancestors_in_tx, node_in_tx};
use crate::dav::locks::{SUBTREE_LOCKS, covering_locks_in_tx, prune_expired_for_nodes_in_tx};
use crate::dav::nodes::find_child_in_tx;
use crate::dav::put::{PutEmptyDav, put_empty_in_tx};
use crate::dav::tree;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// Maximum active shared locks allowed on a single resource (matches `fvoci_webdav::MAX_SHARED_LOCKS`).
pub const MAX_SHARED_LOCKS_PER_NODE: usize = 64;

/// Where a new lock goes.
#[derive(Debug, Clone, Copy)]
pub enum DavLockPlace<'a> {
    /// An existing node.
    Node(&'a str),
    /// The member `name` of the collection `parent_id`, which the request found free: an
    /// empty resource is made for the lock, unless one is there by the time the tree is
    /// held, which is then locked as it is.
    Unmapped {
        /// The collection.
        parent_id: &'a str,
        /// The member's name.
        name: &'a str,
    },
}

/// Inputs to acquire a new WebDAV write lock.
#[derive(Debug, Clone, Copy)]
pub struct NewDavLock<'a> {
    /// Where the lock goes.
    pub place: DavLockPlace<'a>,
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
    /// What the request's checks found of the parent an unmapped URL's resource is made
    /// in, checked again with the tree held when the resource is to be made.
    pub guard: DavWriteGuard<'a>,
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
        /// The node locked.
        node: Box<DavNode>,
        /// Whether the node was made for the lock (`201 Created`).
        made: bool,
    },
    /// Conflicting lock on the target, an ancestor (`depth = 'infinity'`), or a descendant.
    Conflict {
        /// `node_id` of the conflicting lock's root (for `<D:no-conflicting-lock><D:href>`).
        conflicting_node_id: String,
    },
    /// Shared lock cap ([`MAX_SHARED_LOCKS_PER_NODE`]) reached on the target resource.
    TooManySharedLocks,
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

/// The locks that hold the place now, with expired ones dropped: on the node and
/// `Depth: infinity` above it, or, for a free name, those of its parent that reach its
/// members.
async fn covering_place_in_tx(
    scope: &mut Scope<'_>,
    params: &NewDavLock<'_>,
    existing: Option<&DavNode>,
) -> Result<Vec<DavLockRecord>, StoreError> {
    let (node_id, parent_id) = match (existing, params.place) {
        (Some(node), _) => (node.id.as_str(), None),
        (None, DavLockPlace::Unmapped { parent_id, .. }) => (parent_id, Some(parent_id)),
        (None, DavLockPlace::Node(_)) => return Err(StoreError::not_found("dav_node")),
    };
    let ancestors = ancestors_in_tx(scope, node_id).await?;
    let mut nodes: Vec<&str> = ancestors.iter().map(String::as_str).collect();
    nodes.push(node_id);
    prune_expired_for_nodes_in_tx(scope, &nodes, params.now).await?;
    let mut covering =
        covering_locks_in_tx(scope, &nodes[..nodes.len() - 1], node_id, params.now).await?;
    // A lock of the parent itself reaches a new member at `Depth: infinity` alone.
    covering.retain(|lock| Some(lock.node_id.as_str()) != parent_id || lock.depth == "infinity");
    Ok(covering)
}

/// The node to lock: the one there, or, for an unmapped place still free, an empty
/// resource made for the lock. Returns whether it was made.
async fn place_node_in_tx(
    scope: &mut Scope<'_>,
    params: &NewDavLock<'_>,
    existing: Option<DavNode>,
) -> Result<(DavNode, bool), StoreError> {
    match (existing, params.place) {
        (Some(node), _) => Ok((node, false)),
        (None, DavLockPlace::Unmapped { parent_id, name }) => {
            let put = PutEmptyDav {
                parent_id,
                name,
                content_type: "application/octet-stream",
                actor_id: params.owner_user_id,
                mtime: None,
                reservation: None,
                complete_upload: None,
                // Checked already, and the tree held since.
                guard: DavWriteGuard::default(),
            };
            Ok((put_empty_in_tx(scope, put).await?.node, true))
        }
        (None, DavLockPlace::Node(_)) => Err(StoreError::not_found("dav_node")),
    }
}

/// Records the lock of `params` on `node_id`.
async fn insert_lock_in_tx(
    scope: &mut Scope<'_>,
    params: &NewDavLock<'_>,
    node_id: &str,
) -> Result<DavLockRecord, StoreError> {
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
        .push_bind(", ", Id(node_id))
        .push_bind(", ", Id(params.owner_user_id))
        .push_bind(", ", params.scope)
        .push_bind(", ", params.depth)
        .push_bind(", ", Param::OptText(params.owner_xml.map(str::to_owned)))
        .push_bind(", ", i64::from(params.timeout_secs))
        .push_bind(", ", Time(params.now))
        .push_bind(", ", Time(expires_at))
        .push(")");
    scope.execute(ins).await?;
    Ok(DavLockRecord {
        token,
        node_id: node_id.to_owned(),
        owner_user_id: params.owner_user_id.to_owned(),
        scope: params.scope.to_owned(),
        depth: params.depth.to_owned(),
        owner_xml: params.owner_xml.map(str::to_owned),
        timeout_secs: params.timeout_secs,
        created_at: params.now,
        expires_at,
    })
}

impl Store {
    /// Atomically acquires a new exclusive or shared write lock at `params.place`, with
    /// its tree held: checks the guard, ancestor `infinity` locks, target locks,
    /// descendant locks (for `Depth: infinity`) and the per-resource shared lock cap
    /// (`64`), then makes the empty resource of a free unmapped place and records the
    /// lock. A refusal changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the node or the parent is not there,
    /// [`StoreError::DavRefused`] if the guard refuses, or [`StoreError::Database`].
    pub async fn create_dav_lock(
        &self,
        params: NewDavLock<'_>,
    ) -> Result<DavLockOutcome, StoreError> {
        self.transaction(async |scope| {
            let anchor = match params.place {
                DavLockPlace::Node(node_id) => node_id,
                DavLockPlace::Unmapped { parent_id, .. } => parent_id,
            };
            tree::lock_trees_in_tx(scope, &[anchor]).await?;
            let existing = match params.place {
                DavLockPlace::Node(node_id) => node_in_tx(scope, node_id).await?,
                DavLockPlace::Unmapped { parent_id, name } => {
                    find_child_in_tx(scope, parent_id, name).await?
                }
            };
            // The place is where the request found it, whatever the lock goes on. The
            // locks the guard asks are of the member the lock adds: a resource made there
            // since the request looked is locked as it is, its locks conflicts of the new.
            if existing.is_none() {
                guard::check_in_tx(scope, &params.guard).await?;
            } else {
                guard::check_places_in_tx(scope, &params.guard).await?;
            }
            let covering = covering_place_in_tx(scope, &params, existing.as_ref()).await?;
            let conflict = covering
                .iter()
                .find(|lock| params.scope == "exclusive" || lock.scope == "exclusive")
                .map(|lock| lock.node_id.clone());
            let conflict = match (conflict, &existing) {
                (Some(node_id), _) => Some(node_id),
                (None, Some(node)) if params.depth == "infinity" => {
                    descendant_conflict_in_tx(scope, &node.id, params.scope, params.now).await?
                }
                (None, _) => None,
            };
            if let Some(conflicting_node_id) = conflict {
                return Ok(DavLockOutcome::Conflict {
                    conflicting_node_id,
                });
            }
            if covering.len() >= MAX_SHARED_LOCKS_PER_NODE {
                return Ok(DavLockOutcome::TooManySharedLocks);
            }
            let (node, made) = place_node_in_tx(scope, &params, existing).await?;
            let created = insert_lock_in_tx(scope, &params, &node.id).await?;
            let mut active_on_target = covering;
            active_on_target.push(created.clone());
            Ok(DavLockOutcome::Acquired {
                created,
                active_on_target,
                node: Box::new(node),
                made,
            })
        })
        .await
    }
}
