//! Bounded in-memory RFC 4918 exclusive write locks and shared runtime state container
//! for `/dav/vault/**`.
//!
//! No mutex guard is ever held across `.await`; every table enforces strict per-user,
//! per-org, and global caps with TTL expiry so rogue clients cannot exhaust server memory
//! or evict another principal's or organization's active locks or scratch entries.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fvoci_model::dav::DavNodeKind;
use fvoci_model::{WorkspaceRole, new_id};
use fvoci_webdav::Depth;

use super::aliases::{EmptyWikiDirEntry, EmptyWikiDirKey, PutAliasEntry, PutAliasKey};
use super::scratch::ScratchEntry;

/// Maximum concurrent in-memory RFC 4918 exclusive locks across all vaults.
const MAX_VAULT_LOCKS: usize = 8_192;

/// Maximum concurrent in-memory RFC 4918 exclusive locks per organization.
const MAX_LOCKS_PER_ORG: usize = 256;

/// Maximum concurrent in-memory RFC 4918 exclusive locks per `user_id` globally across all orgs.
const MAX_LOCKS_PER_USER: usize = 64;

/// Default lock TTL when the client omits `Timeout` or requests `Infinite` (30 min).
pub(crate) const DEFAULT_VAULT_LOCK_TTL: Duration = Duration::from_mins(30);

/// Maximum granted lock TTL (24 hours).
pub(crate) const MAX_VAULT_LOCK_TTL: Duration = Duration::from_hours(24);

/// Which paths around a target are checked for blocking RFC 4918 write locks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteLockScope {
    TargetOnly,
    TargetAndParent,
    SubtreeAndParent,
}

/// Whether a lock is shared across workspace members or isolated to a scratch owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockVisibility {
    /// Normal container/folder/note/attachment lock visible to all workspace readers.
    Shared,
    /// Principal-private scratch lock visible only to the locking user.
    ScratchPrivate,
}

/// Borrowed workspace-scoped vault path key (for RFC 4918 locks).
#[derive(Debug, Clone, Copy)]
pub(crate) struct VaultKey<'a> {
    pub(crate) org_id: &'a str,
    pub(crate) workspace_id: &'a str,
    pub(crate) path: &'a str,
}

impl<'a> VaultKey<'a> {
    /// Creates a borrowed key for `(org_id, workspace_id, path)`.
    #[must_use]
    pub(crate) const fn new(org_id: &'a str, workspace_id: &'a str, path: &'a str) -> Self {
        Self {
            org_id,
            workspace_id,
            path,
        }
    }

    pub(super) fn owned_for_lock(
        self,
        owner_user_id: &str,
        visibility: LockVisibility,
    ) -> VaultPathKey {
        let scratch_owner = match visibility {
            LockVisibility::Shared => None,
            LockVisibility::ScratchPrivate => Some(owner_user_id.to_owned()),
        };
        VaultPathKey {
            org_id: self.org_id.to_owned(),
            workspace_id: self.workspace_id.to_owned(),
            path: self.path.to_owned(),
            scratch_owner,
        }
    }
}

/// Owned key scoping an in-memory vault lock to one workspace path (and user for scratch paths).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct VaultPathKey {
    pub(super) org_id: String,
    pub(super) workspace_id: String,
    pub(super) path: String,
    pub(super) scratch_owner: Option<String>,
}

/// Borrowed principal-private key scoping a scratch quarantine entry to one user.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ScratchKey<'a> {
    pub(crate) org_id: &'a str,
    pub(crate) workspace_id: &'a str,
    pub(crate) user_id: &'a str,
    pub(crate) path: &'a str,
}

impl<'a> ScratchKey<'a> {
    /// Creates a borrowed key for `(org_id, workspace_id, user_id, path)`.
    #[must_use]
    pub(crate) const fn new(
        org_id: &'a str,
        workspace_id: &'a str,
        user_id: &'a str,
        path: &'a str,
    ) -> Self {
        Self {
            org_id,
            workspace_id,
            user_id,
            path,
        }
    }

    pub(super) fn owned(self) -> ScratchPathKey {
        ScratchPathKey {
            org_id: self.org_id.to_owned(),
            workspace_id: self.workspace_id.to_owned(),
            user_id: self.user_id.to_owned(),
            path: self.path.to_owned(),
        }
    }
}

/// Owned key scoping an in-memory scratch entry strictly to one `(org, workspace, user, path)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct ScratchPathKey {
    pub(super) org_id: String,
    pub(super) workspace_id: String,
    pub(super) user_id: String,
    pub(super) path: String,
}

/// Active RFC 4918 exclusive write lock held in memory for a vault path.
#[derive(Debug, Clone)]
pub(crate) struct VaultLock {
    /// Lock token UUID (formatted as `opaquelocktoken:<token>`).
    pub(crate) token: String,
    /// User who created the lock.
    pub(crate) owner_user_id: String,
    /// Optional validated `<D:owner>` XML element.
    pub(crate) owner_xml: Option<String>,
    /// Lock depth (`0` or `infinity`).
    pub(crate) depth: Depth,
    /// Monotonic expiry instant.
    pub(crate) expires_at: Instant,
    /// Normalized relative vault path where the lock is rooted.
    pub(crate) path: String,
    /// Whether the locked root is a collection (trailing `/` in `<D:lockroot>`) or resource.
    pub(crate) kind: DavNodeKind,
}

impl VaultLock {
    /// Remaining lock lifetime in whole seconds.
    #[must_use]
    pub(crate) fn remaining(&self, now: Instant) -> Duration {
        self.expires_at.saturating_duration_since(now)
    }
}

/// Why acquiring a new exclusive write lock failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcquireLockError {
    /// A conflicting lock covers the target, an ancestor, or a descendant (`423 Locked`).
    Conflict { path: String, kind: DavNodeKind },
    /// Per-user, per-org, or global lock capacity is full (`507 Insufficient Storage`).
    StorageFull,
}

/// Why a lock refresh or unlock was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockAuthError {
    /// Caller neither owns the lock nor administers the workspace (`403`).
    Forbidden,
}

#[derive(Debug, Default)]
pub(super) struct VaultState {
    pub(super) locks: HashMap<VaultPathKey, VaultLock>,
    pub(super) scratch: HashMap<ScratchPathKey, ScratchEntry>,
    pub(super) scratch_bytes: usize,
    pub(super) next_scratch_generation: u64,
    pub(super) empty_wiki_dirs: HashMap<EmptyWikiDirKey, EmptyWikiDirEntry>,
    pub(super) put_aliases: HashMap<PutAliasKey, PutAliasEntry>,
}

impl VaultState {
    pub(super) fn next_generation(&mut self) -> u64 {
        self.next_scratch_generation = self.next_scratch_generation.wrapping_add(1).max(1);
        self.next_scratch_generation
    }
}

/// Shared process-wide in-memory state for `/dav/vault/**` locks, scratch quarantine,
/// empty Wiki folders, and `PUT` path aliases.
#[derive(Debug, Default)]
pub(crate) struct VaultRuntime {
    pub(super) state: Mutex<VaultState>,
}

/// Parameters for acquiring an exclusive write lock on a vault path.
#[derive(Debug, Clone)]
pub(crate) struct LockSpec<'a> {
    pub(crate) owner_user_id: &'a str,
    pub(crate) kind: DavNodeKind,
    pub(crate) visibility: LockVisibility,
    pub(crate) depth: Depth,
    pub(crate) owner_xml: Option<String>,
    pub(crate) ttl: Duration,
}

impl VaultRuntime {
    /// Acquires an exclusive write lock on `key` if no conflicting lock exists on `key`,
    /// an `infinity` ancestor, or (when `spec.depth == Infinity`) any descendant.
    ///
    /// Never evicts an unexpired lock; returns [`AcquireLockError::StorageFull`] when the
    /// per-user, per-org, or global lock cap is reached.
    ///
    /// # Errors
    ///
    /// Returns [`AcquireLockError::Conflict`] (`423`) or [`AcquireLockError::StorageFull`] (`507`).
    pub(crate) fn acquire_lock(
        &self,
        key: VaultKey<'_>,
        spec: LockSpec<'_>,
    ) -> Result<VaultLock, AcquireLockError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        if let Some((path, conflict_kind)) =
            conflicting_lock(&state.locks, key, spec.owner_user_id, spec.depth)
        {
            return Err(AcquireLockError::Conflict {
                path,
                kind: conflict_kind,
            });
        }
        if !has_lock_capacity(&state.locks, key.org_id, spec.owner_user_id) {
            return Err(AcquireLockError::StorageFull);
        }
        let lock = VaultLock {
            token: new_id(),
            owner_user_id: spec.owner_user_id.to_owned(),
            owner_xml: spec.owner_xml,
            depth: spec.depth,
            expires_at: now + spec.ttl.clamp(Duration::from_secs(1), MAX_VAULT_LOCK_TTL),
            path: key.path.to_owned(),
            kind: spec.kind,
        };
        state.locks.insert(
            key.owned_for_lock(spec.owner_user_id, spec.visibility),
            lock.clone(),
        );
        Ok(lock)
    }

    /// Refreshes a covering lock matching one of `submitted_tokens`.
    ///
    /// # Errors
    ///
    /// Returns [`LockAuthError::Forbidden`] if caller may not refresh the lock.
    pub(crate) fn refresh_lock(
        &self,
        key: VaultKey<'_>,
        user_id: &str,
        role: WorkspaceRole,
        submitted_tokens: &[String],
        ttl: Duration,
    ) -> Result<Option<VaultLock>, LockAuthError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        let found_key = covering_lock_keys(&state.locks, key, user_id)
            .into_iter()
            .find(|k| {
                state
                    .locks
                    .get(k)
                    .is_some_and(|l| submitted_tokens.iter().any(|t| t == &l.token))
            });
        let Some(found) = found_key else {
            return Ok(None);
        };
        let lock = state
            .locks
            .get_mut(&found)
            .expect("key came from covering_lock_keys");
        if lock.owner_user_id != user_id && role != WorkspaceRole::Admin {
            return Err(LockAuthError::Forbidden);
        }
        lock.expires_at = now + ttl.clamp(Duration::from_secs(1), MAX_VAULT_LOCK_TTL);
        Ok(Some(lock.clone()))
    }

    /// Removes a covering lock matching `token_id`.
    ///
    /// # Errors
    ///
    /// Returns [`LockAuthError::Forbidden`] if caller may not remove the lock.
    pub(crate) fn unlock(
        &self,
        key: VaultKey<'_>,
        user_id: &str,
        role: WorkspaceRole,
        token_id: &str,
    ) -> Result<bool, LockAuthError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        let found_key = covering_lock_keys(&state.locks, key, user_id)
            .into_iter()
            .find(|k| state.locks.get(k).is_some_and(|l| l.token == token_id));
        let Some(found) = found_key else {
            return Ok(false);
        };
        if let Some(lock) = state.locks.get(&found)
            && lock.owner_user_id != user_id
            && role != WorkspaceRole::Admin
        {
            return Err(LockAuthError::Forbidden);
        }
        state.locks.remove(&found);
        Ok(true)
    }

    /// Lists all active locks visible to `user_id` covering `key`.
    #[must_use]
    pub(crate) fn covering_locks(&self, key: VaultKey<'_>, user_id: &str) -> Vec<VaultLock> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        covering_lock_keys(&state.locks, key, user_id)
            .into_iter()
            .filter_map(|k| state.locks.get(&k).cloned())
            .collect()
    }

    /// Verifies that every active lock covering `key` (plus parent membership or subtree
    /// when requested) is owned by `user_id` AND satisfied by `submitted_tokens`.
    ///
    /// # Errors
    ///
    /// Returns the first blocking locked `(path, kind)` (`423 Locked`).
    pub(crate) fn check_write_locks(
        &self,
        key: VaultKey<'_>,
        user_id: &str,
        scope: WriteLockScope,
        submitted_tokens: &[String],
    ) -> Result<(), (String, DavNodeKind)> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        check_write_locks_in_state(&state.locks, key, user_id, scope, submitted_tokens)
    }
}

pub(super) fn check_write_locks_in_state(
    locks: &HashMap<VaultPathKey, VaultLock>,
    key: VaultKey<'_>,
    user_id: &str,
    scope: WriteLockScope,
    submitted_tokens: &[String],
) -> Result<(), (String, DavNodeKind)> {
    for (entry_key, lock) in locks {
        if !lock_visible_to(entry_key, key, user_id) {
            continue;
        }
        if lock_covers_write(&entry_key.path, lock.depth, key.path, scope) {
            let satisfied =
                lock.owner_user_id == user_id && submitted_tokens.iter().any(|t| t == &lock.token);
            if !satisfied {
                return Err((lock.path.clone(), lock.kind));
            }
        }
    }
    Ok(())
}

fn has_lock_capacity(
    locks: &HashMap<VaultPathKey, VaultLock>,
    org_id: &str,
    user_id: &str,
) -> bool {
    if locks.len() >= MAX_VAULT_LOCKS {
        return false;
    }
    let mut org_count = 0_usize;
    let mut user_count = 0_usize;
    for (k, lock) in locks {
        if k.org_id == org_id {
            org_count += 1;
        }
        if lock.owner_user_id == user_id {
            user_count += 1;
        }
    }
    org_count < MAX_LOCKS_PER_ORG && user_count < MAX_LOCKS_PER_USER
}

pub(super) fn sweep_locks(locks: &mut HashMap<VaultPathKey, VaultLock>, now: Instant) {
    locks.retain(|_, lock| lock.expires_at > now);
}

fn is_strict_ancestor(ancestor: &str, path: &str) -> bool {
    if ancestor.is_empty() {
        return !path.is_empty();
    }
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn direct_parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rsplit_once('/').map_or("", |(parent, _)| parent))
}

fn lock_visible_to(entry_key: &VaultPathKey, key: VaultKey<'_>, user_id: &str) -> bool {
    entry_key.org_id == key.org_id
        && entry_key.workspace_id == key.workspace_id
        && (entry_key.scratch_owner.is_none()
            || entry_key.scratch_owner.as_deref() == Some(user_id))
}

fn covering_lock_keys(
    locks: &HashMap<VaultPathKey, VaultLock>,
    key: VaultKey<'_>,
    user_id: &str,
) -> Vec<VaultPathKey> {
    locks
        .iter()
        .filter(|(k, lock)| {
            lock_visible_to(k, key, user_id)
                && (k.path == key.path
                    || (lock.depth == Depth::Infinity && is_strict_ancestor(&k.path, key.path)))
        })
        .map(|(k, _)| k.clone())
        .collect()
}

fn conflicting_lock(
    locks: &HashMap<VaultPathKey, VaultLock>,
    key: VaultKey<'_>,
    user_id: &str,
    requested_depth: Depth,
) -> Option<(String, DavNodeKind)> {
    for (k, lock) in locks {
        if !lock_visible_to(k, key, user_id) {
            continue;
        }
        if k.path == key.path
            || (lock.depth == Depth::Infinity && is_strict_ancestor(&k.path, key.path))
            || (requested_depth == Depth::Infinity && is_strict_ancestor(key.path, &k.path))
        {
            return Some((lock.path.clone(), lock.kind));
        }
    }
    None
}

fn lock_covers_write(
    lock_path: &str,
    lock_depth: Depth,
    target_path: &str,
    scope: WriteLockScope,
) -> bool {
    if lock_path == target_path {
        return true;
    }
    if lock_depth == Depth::Infinity && is_strict_ancestor(lock_path, target_path) {
        return true;
    }
    let check_parent = matches!(
        scope,
        WriteLockScope::TargetAndParent | WriteLockScope::SubtreeAndParent
    );
    if check_parent && direct_parent(target_path) == Some(lock_path) {
        return true;
    }
    scope == WriteLockScope::SubtreeAndParent && is_strict_ancestor(target_path, lock_path)
}
