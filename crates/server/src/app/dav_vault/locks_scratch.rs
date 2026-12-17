//! Bounded in-memory RFC 4918 exclusive write locks, empty Wiki folder markers, and
//! short-lived `PUT` path aliases for `/dav/vault/**`.
//!
//! No mutex guard is ever held across `.await`; every table enforces a strict upper entry
//! count and TTL expiry so rogue clients cannot exhaust server memory.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fvoci_model::{WorkspaceRole, new_id};
use fvoci_webdav::Depth;

use super::scratch::ScratchEntry;

/// Maximum concurrent in-memory RFC 4918 exclusive locks across all vaults.
const MAX_VAULT_LOCKS: usize = 4_096;

/// Default lock TTL when the client omits `Timeout` or requests `Infinite` (30 min).
pub(crate) const DEFAULT_VAULT_LOCK_TTL: Duration = Duration::from_mins(30);

/// Maximum granted lock TTL (24 hours).
pub(crate) const MAX_VAULT_LOCK_TTL: Duration = Duration::from_hours(24);

/// Maximum remembered empty Wiki page directories created by `MKCOL` before first child.
const MAX_EMPTY_WIKI_DIRS: usize = 1_024;

/// TTL for empty Wiki page directory markers (1 hour).
const EMPTY_WIKI_DIR_TTL: Duration = Duration::from_hours(1);

/// Maximum remembered `PUT` creation path aliases (for Finder 0-byte `PUT` -> `LOCK` -> `PUT`).
const MAX_PUT_ALIASES: usize = 2_048;

/// TTL for `PUT` creation path aliases (15 min).
const PUT_ALIAS_TTL: Duration = Duration::from_mins(15);

/// Which paths around a target are checked for blocking RFC 4918 write locks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteLockScope {
    TargetOnly,
    TargetAndParent,
    SubtreeAndParent,
}

/// Borrowed workspace-scoped vault path key.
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

    pub(super) fn owned(self) -> VaultPathKey {
        VaultPathKey {
            org_id: self.org_id.to_owned(),
            workspace_id: self.workspace_id.to_owned(),
            path: self.path.to_owned(),
        }
    }
}

/// Owned key scoping an in-memory vault lock or scratch item to one workspace path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct VaultPathKey {
    pub(super) org_id: String,
    pub(super) workspace_id: String,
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
}

impl VaultLock {
    /// Remaining lock lifetime in whole seconds.
    #[must_use]
    pub(crate) fn remaining(&self, now: Instant) -> Duration {
        self.expires_at.saturating_duration_since(now)
    }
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
    pub(super) scratch: HashMap<VaultPathKey, ScratchEntry>,
    pub(super) scratch_bytes: usize,
    empty_wiki_dirs: HashMap<(String, String, String), Instant>,
    put_aliases: HashMap<(String, String, String, String), (String, Instant)>,
}

/// Shared process-wide in-memory state for `/dav/vault/**` locks, scratch quarantine,
/// empty Wiki folders, and `PUT` path aliases.
#[derive(Debug, Default)]
pub(crate) struct VaultRuntime {
    pub(super) state: Mutex<VaultState>,
}

impl VaultRuntime {
    /// Acquires an exclusive write lock on `key` if no conflicting lock exists on `key`,
    /// an `infinity` ancestor, or (when `depth == Infinity`) any descendant.
    ///
    /// # Errors
    ///
    /// Returns the conflicting locked path on conflict (`423 Locked`).
    pub(crate) fn acquire_lock(
        &self,
        key: VaultKey<'_>,
        owner_user_id: &str,
        depth: Depth,
        owner_xml: Option<String>,
        ttl: Duration,
    ) -> Result<VaultLock, String> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        if let Some(conflict) = conflicting_lock(&state.locks, key, depth) {
            return Err(conflict);
        }
        if state.locks.len() >= MAX_VAULT_LOCKS
            && let Some(oldest) = oldest_key(&state.locks, |v| v.expires_at)
        {
            state.locks.remove(&oldest);
        }
        let lock = VaultLock {
            token: new_id(),
            owner_user_id: owner_user_id.to_owned(),
            owner_xml,
            depth,
            expires_at: now + ttl.clamp(Duration::from_secs(1), MAX_VAULT_LOCK_TTL),
            path: key.path.to_owned(),
        };
        state.locks.insert(key.owned(), lock.clone());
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
        let found_key = covering_lock_keys(&state.locks, key).into_iter().find(|k| {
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
        let found_key = covering_lock_keys(&state.locks, key)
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

    /// Lists all active locks covering `key` (directly or via `Depth: infinity` ancestor).
    #[must_use]
    pub(crate) fn covering_locks(&self, key: VaultKey<'_>) -> Vec<VaultLock> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        covering_lock_keys(&state.locks, key)
            .into_iter()
            .filter_map(|k| state.locks.get(&k).cloned())
            .collect()
    }

    /// Verifies that every active lock covering `key` (plus parent membership or subtree
    /// when requested) is satisfied by `submitted_tokens`.
    ///
    /// # Errors
    ///
    /// Returns the first blocking locked path (`423 Locked`).
    pub(crate) fn check_write_locks(
        &self,
        key: VaultKey<'_>,
        scope: WriteLockScope,
        submitted_tokens: &[String],
    ) -> Result<(), String> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, now);
        for (entry_key, lock) in &state.locks {
            if entry_key.org_id != key.org_id || entry_key.workspace_id != key.workspace_id {
                continue;
            }
            if lock_covers_write(&entry_key.path, lock.depth, key.path, scope)
                && !submitted_tokens.iter().any(|t| t == &lock.token)
            {
                return Err(lock.path.clone());
            }
        }
        Ok(())
    }

    /// Marks `page_id` as having an active empty Wiki subfolder (after `MKCOL`).
    pub(crate) fn mark_empty_wiki_dir(&self, org_id: &str, workspace_id: &str, page_id: &str) {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.retain(|_, exp| *exp > now);
        if state.empty_wiki_dirs.len() >= MAX_EMPTY_WIKI_DIRS
            && let Some(oldest) = oldest_key(&state.empty_wiki_dirs, |exp| *exp)
        {
            state.empty_wiki_dirs.remove(&oldest);
        }
        state.empty_wiki_dirs.insert(
            (
                org_id.to_owned(),
                workspace_id.to_owned(),
                page_id.to_owned(),
            ),
            now + EMPTY_WIKI_DIR_TTL,
        );
    }

    /// Whether `page_id` currently has an open empty Wiki subfolder marker.
    #[must_use]
    pub(crate) fn has_empty_wiki_dir(
        &self,
        org_id: &str,
        workspace_id: &str,
        page_id: &str,
    ) -> bool {
        let now = Instant::now();
        let state = self.state.lock().expect("vault runtime lock poisoned");
        state
            .empty_wiki_dirs
            .get(&(
                org_id.to_owned(),
                workspace_id.to_owned(),
                page_id.to_owned(),
            ))
            .is_some_and(|exp| *exp > now)
    }

    /// Clears the empty Wiki subfolder marker for `page_id`.
    pub(crate) fn clear_empty_wiki_dir(&self, org_id: &str, workspace_id: &str, page_id: &str) {
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.remove(&(
            org_id.to_owned(),
            workspace_id.to_owned(),
            page_id.to_owned(),
        ));
    }

    /// Records a short-lived path alias from a client-chosen `PUT` path to the created `block_id`.
    pub(crate) fn record_put_alias(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        rel_path: &str,
        block_id: &str,
    ) {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.put_aliases.retain(|_, (_, exp)| *exp > now);
        if state.put_aliases.len() >= MAX_PUT_ALIASES
            && let Some(oldest) = oldest_key(&state.put_aliases, |(_, exp)| *exp)
        {
            state.put_aliases.remove(&oldest);
        }
        state.put_aliases.insert(
            (
                org_id.to_owned(),
                workspace_id.to_owned(),
                container_id.to_owned(),
                rel_path.to_owned(),
            ),
            (block_id.to_owned(), now + PUT_ALIAS_TTL),
        );
    }

    /// Resolves a short-lived `PUT` path alias to its `block_id`, if unexpired.
    #[must_use]
    pub(crate) fn lookup_put_alias(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        rel_path: &str,
    ) -> Option<String> {
        let now = Instant::now();
        let state = self.state.lock().expect("vault runtime lock poisoned");
        state
            .put_aliases
            .get(&(
                org_id.to_owned(),
                workspace_id.to_owned(),
                container_id.to_owned(),
                rel_path.to_owned(),
            ))
            .filter(|(_, exp)| *exp > now)
            .map(|(id, _)| id.clone())
    }

    /// Removes all path aliases pointing to `block_id`.
    pub(crate) fn clear_put_aliases_for_block(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        block_id: &str,
    ) {
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.put_aliases.retain(|(o, w, c, _), (id, _)| {
            !(o == org_id && w == workspace_id && c == container_id && id == block_id)
        });
    }
}

pub(super) fn oldest_key<K: Clone, V>(
    map: &HashMap<K, V>,
    expiry: impl Fn(&V) -> Instant,
) -> Option<K> {
    map.iter()
        .min_by_key(|(_, val)| expiry(val))
        .map(|(key, _)| key.clone())
}

fn sweep_locks(locks: &mut HashMap<VaultPathKey, VaultLock>, now: Instant) {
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

fn covering_lock_keys(
    locks: &HashMap<VaultPathKey, VaultLock>,
    key: VaultKey<'_>,
) -> Vec<VaultPathKey> {
    locks
        .iter()
        .filter(|(k, lock)| {
            k.org_id == key.org_id
                && k.workspace_id == key.workspace_id
                && (k.path == key.path
                    || (lock.depth == Depth::Infinity && is_strict_ancestor(&k.path, key.path)))
        })
        .map(|(k, _)| k.clone())
        .collect()
}

fn conflicting_lock(
    locks: &HashMap<VaultPathKey, VaultLock>,
    key: VaultKey<'_>,
    requested_depth: Depth,
) -> Option<String> {
    for (k, lock) in locks {
        if k.org_id != key.org_id || k.workspace_id != key.workspace_id {
            continue;
        }
        if k.path == key.path
            || (lock.depth == Depth::Infinity && is_strict_ancestor(&k.path, key.path))
            || (requested_depth == Depth::Infinity && is_strict_ancestor(key.path, &k.path))
        {
            return Some(lock.path.clone());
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
