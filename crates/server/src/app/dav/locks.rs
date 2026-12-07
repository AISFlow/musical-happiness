//! Logic-layer WebDAV Class 2 write-lock operations, keeping `api/dav/` decoupled from
//! `fvoci_store` types.

use fvoci_model::dav::{DavLockRecord, DavNode, DavWriteGuard};
use fvoci_store::dav::{DavLockOutcome, DavLockPlace, NewDavLock};
use fvoci_webdav::{Depth, LockScope};

use super::DavWriteError;
use crate::app::App;
use crate::error::AppError;

/// Where a new lock goes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum DavLockAt<'a> {
    /// An existing node.
    Node(&'a str),
    /// The free member `name` of the collection `parent_id` (RFC 4918 §7.3).
    Unmapped { parent_id: &'a str, name: &'a str },
}

/// Inputs for acquiring a new RFC 4918 Class 2 write lock.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DavCreateLock<'a> {
    /// Where the lock goes.
    pub(crate) at: DavLockAt<'a>,
    /// Owning user UUID.
    pub(crate) owner_user_id: &'a str,
    /// Exclusive or shared write lock.
    pub(crate) scope: LockScope,
    /// `Depth::Zero` or `Depth::Infinity`.
    pub(crate) depth: Depth,
    /// Optional canonical `<D:owner>` XML fragment (`<= 16 KiB`).
    pub(crate) owner_xml: Option<&'a str>,
    /// Granted timeout in seconds (`1..=86400`).
    pub(crate) timeout_secs: i32,
    /// Current timestamp (ms since Unix epoch).
    pub(crate) now: i64,
    /// What the request's checks found of an unmapped URL's parent.
    pub(crate) guard: DavWriteGuard<'a>,
}

/// Logic-layer outcome of creating a new write lock.
#[derive(Debug, Clone)]
pub(crate) enum DavLockGrant {
    /// Lock acquired; carries the newly created lock and all active locks on the target.
    Acquired {
        created: DavLockRecord,
        active_on_target: Vec<DavLockRecord>,
        /// The node locked, and whether it was made for the lock.
        node: Box<DavNode>,
        made: bool,
    },
    /// Conflicting lock exists on target, an ancestor (`Depth: infinity`), or a descendant.
    Conflict { conflicting_node_id: String },
    /// Per-resource shared lock ceiling (`64`) reached.
    TooManySharedLocks,
}

impl App {
    /// Lists every unexpired lock covering `target_id` (locks directly on `target_id` plus
    /// `Depth: infinity` locks on any strict ancestor in `ancestor_ids`).
    ///
    /// # Errors
    ///
    /// Returns database errors mapped to [`AppError`].
    pub(crate) async fn list_covering_dav_locks(
        &self,
        ancestor_ids: &[&str],
        target_id: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, AppError> {
        Ok(self
            .store()
            .list_covering_dav_locks(ancestor_ids, target_id, now)
            .await?)
    }

    /// Lists every unexpired lock on `node_id` or any descendant of `node_id`.
    ///
    /// # Errors
    ///
    /// Returns database errors mapped to [`AppError`].
    pub(crate) async fn list_subtree_dav_locks(
        &self,
        node_id: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, AppError> {
        Ok(self.store().list_subtree_dav_locks(node_id, now).await?)
    }

    /// Atomically acquires a write lock at `params.at`, making the empty resource of an
    /// unmapped URL in the same transaction.
    ///
    /// # Errors
    ///
    /// Returns `404` if the target disappeared, the guard's refusal, or database errors.
    pub(crate) async fn create_dav_lock(
        &self,
        params: DavCreateLock<'_>,
    ) -> Result<DavLockGrant, DavWriteError> {
        let scope = match params.scope {
            LockScope::Exclusive => "exclusive",
            LockScope::Shared => "shared",
        };
        let depth = match params.depth {
            Depth::Infinity => "infinity",
            Depth::Zero | Depth::One => "0",
        };
        let outcome = self
            .store()
            .create_dav_lock(NewDavLock {
                place: match params.at {
                    DavLockAt::Node(node_id) => DavLockPlace::Node(node_id),
                    DavLockAt::Unmapped { parent_id, name } => {
                        DavLockPlace::Unmapped { parent_id, name }
                    }
                },
                owner_user_id: params.owner_user_id,
                scope,
                depth,
                owner_xml: params.owner_xml,
                timeout_secs: params.timeout_secs,
                now: params.now,
                guard: params.guard,
            })
            .await?;
        Ok(match outcome {
            DavLockOutcome::Acquired {
                created,
                active_on_target,
                node,
                made,
            } => DavLockGrant::Acquired {
                created,
                active_on_target,
                node,
                made,
            },
            DavLockOutcome::Conflict {
                conflicting_node_id,
            } => DavLockGrant::Conflict {
                conflicting_node_id,
            },
            DavLockOutcome::TooManySharedLocks => DavLockGrant::TooManySharedLocks,
        })
    }

    /// Refreshes an active lock covering `target_id` directly or indirectly via an ancestor.
    ///
    /// # Errors
    ///
    /// Returns database errors mapped to [`AppError`].
    pub(crate) async fn refresh_dav_lock(
        &self,
        token: &str,
        ancestor_ids: &[&str],
        target_id: &str,
        timeout_secs: i32,
        now: i64,
    ) -> Result<Option<DavLockRecord>, AppError> {
        Ok(self
            .store()
            .refresh_dav_lock(token, ancestor_ids, target_id, timeout_secs, now)
            .await?)
    }

    /// Removes an active lock covering `target_id` directly or indirectly via an ancestor.
    ///
    /// # Errors
    ///
    /// Returns database errors mapped to [`AppError`].
    pub(crate) async fn unlock_dav_lock(
        &self,
        token: &str,
        ancestor_ids: &[&str],
        target_id: &str,
        now: i64,
    ) -> Result<bool, AppError> {
        Ok(self
            .store()
            .unlock_dav_lock(token, ancestor_ids, target_id, now)
            .await?)
    }

    /// Lists active locks blocking a write to `(parent_id, name)` (for TUS completion).
    ///
    /// # Errors
    ///
    /// Returns database errors mapped to [`AppError`].
    pub(crate) async fn list_locks_blocking_dav_target(
        &self,
        parent_id: &str,
        name: &str,
        now: i64,
    ) -> Result<Vec<DavLockRecord>, AppError> {
        Ok(self
            .store()
            .list_locks_blocking_dav_target(parent_id, name, now)
            .await?)
    }
}
