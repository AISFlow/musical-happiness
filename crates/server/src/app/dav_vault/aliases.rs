//! Bounded in-memory empty Wiki folder markers and short-lived `PUT` creation path
//! aliases for `/dav/vault/**`.
//!
//! Enforces global per-`user_id`, per-`org_id`, and global ceilings without ever evicting
//! another organization's or another user's unexpired entry.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::VaultWorkspace;
use super::lock_path::LockPath;
use super::locks_scratch::{
    LockVisibility, VaultKey, VaultPathKey, VaultRuntime, VaultState, sweep_locks,
};
use super::scratch::ScratchError;

/// Maximum remembered empty Wiki page directories across all vaults.
const MAX_EMPTY_WIKI_DIRS: usize = 4_096;

/// Maximum remembered empty Wiki page directories per organization.
const MAX_EMPTY_WIKI_DIRS_PER_ORG: usize = 256;

/// Maximum remembered empty Wiki page directories per `user_id` globally across all orgs.
const MAX_EMPTY_WIKI_DIRS_PER_USER: usize = 64;

/// TTL for empty Wiki page directory markers (1 hour).
const EMPTY_WIKI_DIR_TTL: Duration = Duration::from_hours(1);

/// Maximum remembered `PUT` creation path aliases across all vaults.
const MAX_PUT_ALIASES: usize = 4_096;

/// Maximum remembered `PUT` creation path aliases per organization.
const MAX_PUT_ALIASES_PER_ORG: usize = 256;

/// Maximum remembered `PUT` creation path aliases per `user_id` globally across all orgs.
const MAX_PUT_ALIASES_PER_USER: usize = 64;

/// TTL for `PUT` creation path aliases (15 min).
const PUT_ALIAS_TTL: Duration = Duration::from_mins(15);

/// Owned key for an empty Wiki page directory marker.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct EmptyWikiDirKey {
    pub(super) org: String,
    pub(super) workspace: String,
    pub(super) page: String,
}

/// Active empty Wiki directory marker with owner attribution for fair per-principal caps.
#[derive(Debug, Clone)]
pub(super) struct EmptyWikiDirEntry {
    pub(super) user_id: String,
    pub(super) expires_at: Instant,
}

/// Owned key for a short-lived `PUT` creation path alias (isolated per `user_id`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct PutAliasKey {
    pub(super) org_id: String,
    pub(super) workspace_id: String,
    pub(super) container_id: String,
    pub(super) user_id: String,
    pub(super) rel_path: String,
}

/// Active `PUT` path alias entry with owner attribution for fair per-principal caps.
#[derive(Debug, Clone)]
pub(super) struct PutAliasEntry {
    pub(super) block_id: String,
    pub(super) user_id: String,
    pub(super) expires_at: Instant,
}

impl VaultRuntime {
    /// Whether `mark_empty_wiki_dir` can accept a marker for `(org_id, workspace_id, user_id, page_id)`
    /// without hitting another user's or org's capacity ceiling.
    #[must_use]
    pub(crate) fn has_empty_wiki_dir_room(
        &self,
        org_id: &str,
        workspace_id: &str,
        user_id: &str,
        page_id: &str,
    ) -> bool {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.retain(|_, v| v.expires_at > now);
        let key = EmptyWikiDirKey {
            org: org_id.to_owned(),
            workspace: workspace_id.to_owned(),
            page: page_id.to_owned(),
        };
        state.empty_wiki_dirs.contains_key(&key) || can_fit_dir(&state, org_id, user_id)
    }

    /// Marks `page_id` as having an active empty Wiki subfolder (after `MKCOL`).
    ///
    /// Enforces global per-user, per-org, and global caps without evicting another user's
    /// or another organization's unexpired marker.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::StorageFull`] (`507`) when the org or global cap is full
    /// of other users' entries and no entry owned by `user_id` can be reclaimed.
    pub(crate) fn mark_empty_wiki_dir(
        &self,
        org_id: &str,
        workspace_id: &str,
        user_id: &str,
        page_id: &str,
    ) -> Result<(), ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.retain(|_, v| v.expires_at > now);
        let key = EmptyWikiDirKey {
            org: org_id.to_owned(),
            workspace: workspace_id.to_owned(),
            page: page_id.to_owned(),
        };
        if !state.empty_wiki_dirs.contains_key(&key) {
            ensure_dir_room(&mut state, org_id, user_id)?;
        }
        state.empty_wiki_dirs.insert(
            key,
            EmptyWikiDirEntry {
                user_id: user_id.to_owned(),
                expires_at: now + EMPTY_WIKI_DIR_TTL,
            },
        );
        Ok(())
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
            .get(&EmptyWikiDirKey {
                org: org_id.to_owned(),
                workspace: workspace_id.to_owned(),
                page: page_id.to_owned(),
            })
            .is_some_and(|e| e.expires_at > now)
    }

    /// Clears the empty Wiki subfolder marker for `page_id`.
    pub(crate) fn clear_empty_wiki_dir(&self, org_id: &str, workspace_id: &str, page_id: &str) {
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.remove(&EmptyWikiDirKey {
            org: org_id.to_owned(),
            workspace: workspace_id.to_owned(),
            page: page_id.to_owned(),
        });
    }

    /// Whether `record_put_alias` has capacity for a path alias for `(org_id, workspace_id, container_id, user_id, rel_path)`.
    #[must_use]
    pub(crate) fn has_put_alias_room(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
        rel_path: &str,
    ) -> bool {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.put_aliases.retain(|_, v| v.expires_at > now);
        let key = PutAliasKey {
            org_id: org_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            container_id: container_id.to_owned(),
            user_id: user_id.to_owned(),
            rel_path: rel_path.to_owned(),
        };
        state.put_aliases.contains_key(&key) || can_fit_alias(&state, org_id, user_id)
    }

    /// Records a short-lived path alias from a client-chosen `PUT` path to `block_id`.
    ///
    /// Enforces global per-user, per-org, and global caps without evicting another user's
    /// or another organization's unexpired alias.
    ///
    /// # Errors
    ///
    /// Returns [`ScratchError::StorageFull`] (`507`) when the org or global cap is full
    /// of other users' entries and no entry owned by `user_id` can be reclaimed.
    pub(crate) fn record_put_alias(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
        rel_path: &str,
        block_id: &str,
    ) -> Result<(), ScratchError> {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.put_aliases.retain(|_, v| v.expires_at > now);
        let key = PutAliasKey {
            org_id: org_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            container_id: container_id.to_owned(),
            user_id: user_id.to_owned(),
            rel_path: rel_path.to_owned(),
        };
        if !state.put_aliases.contains_key(&key) {
            ensure_alias_room(&mut state, org_id, user_id)?;
        }
        // An alias kept for a lock (`keep_put_alias`) is not cut short by the next `PUT`.
        let kept_until = state
            .put_aliases
            .get(&key)
            .filter(|kept| kept.block_id == block_id)
            .map_or(now, |kept| kept.expires_at);
        state.put_aliases.insert(
            key,
            PutAliasEntry {
                block_id: block_id.to_owned(),
                user_id: user_id.to_owned(),
                expires_at: kept_until.max(now + PUT_ALIAS_TTL),
            },
        );
        Ok(())
    }

    /// Moves the lock `user_id` holds on `from` to `to`, and returns when it ends. A lock
    /// that is on `to` already stays and the moved one is given up: a note has one
    /// exclusive lock.
    pub(super) fn move_lock(&self, from: VaultKey<'_>, to: &str, user_id: &str) -> Option<Instant> {
        if from.path == to {
            return None;
        }
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        sweep_locks(&mut state.locks, Instant::now());
        let held = from.owned_for_lock(user_id, LockVisibility::Shared);
        if state.locks.get(&held)?.owner_user_id != user_id {
            return None;
        }
        let mut lock = state.locks.remove(&held)?;
        let moved = VaultPathKey {
            path: to.to_owned(),
            ..held
        };
        if state.locks.contains_key(&moved) {
            return None;
        }
        to.clone_into(&mut lock.path);
        let lock_ends = lock.expires_at;
        state.locks.insert(moved, lock);
        Some(lock_ends)
    }

    /// Keeps `alias`, if it is one, at least until `until`: a lock taken by it may last
    /// longer than it would, and is refreshed and given back by it.
    pub(super) fn keep_put_alias(&self, alias: &PutAliasKey, until: Instant) {
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        if let Some(entry) = state.put_aliases.get_mut(alias) {
            entry.expires_at = entry.expires_at.max(until);
        }
    }

    /// Resolves a short-lived `PUT` path alias owned by `user_id` to its `block_id`, if unexpired.
    #[must_use]
    pub(crate) fn lookup_put_alias(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
        rel_path: &str,
    ) -> Option<String> {
        let now = Instant::now();
        let state = self.state.lock().expect("vault runtime lock poisoned");
        state
            .put_aliases
            .get(&PutAliasKey {
                org_id: org_id.to_owned(),
                workspace_id: workspace_id.to_owned(),
                container_id: container_id.to_owned(),
                user_id: user_id.to_owned(),
                rel_path: rel_path.to_owned(),
            })
            .filter(|e| e.expires_at > now)
            .map(|e| e.block_id.clone())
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
        state.put_aliases.retain(|k, v| {
            !(k.org_id == org_id
                && k.workspace_id == workspace_id
                && k.container_id == container_id
                && v.block_id == block_id)
        });
    }
}

impl VaultWorkspace {
    /// Whether the caller's own `PUT` gave some note the path `rel` ([`Self::find_note`]).
    #[must_use]
    pub(crate) fn is_put_alias(&self, container_id: &str, rel: &[String]) -> bool {
        self.runtime()
            .lookup_put_alias(
                &self.org_id,
                &self.workspace_id,
                container_id,
                &self.user_id,
                &rel.join("/"),
            )
            .is_some()
    }

    /// Keeps the alias `rel`, if there is one, at least until `until`.
    pub(crate) fn keep_put_alias(&self, container_id: &str, rel: &[String], until: Instant) {
        let alias = PutAliasKey {
            org_id: self.org_id.clone(),
            workspace_id: self.workspace_id.clone(),
            container_id: container_id.to_owned(),
            user_id: self.user_id.clone(),
            rel_path: rel.join("/"),
        };
        self.runtime().keep_put_alias(&alias, until);
    }

    /// Moves the caller's lock on `from` to `to`, another path of the same note, and
    /// returns when it ends; `None` if there is none to move.
    pub(crate) fn move_lock(&self, from: &LockPath, to: &LockPath) -> Option<Instant> {
        self.runtime().move_lock(
            VaultKey::new(&self.org_id, &self.workspace_id, &from.key()),
            &to.key(),
            &self.user_id,
        )
    }
}

fn dir_eviction_victim(
    state: &VaultState,
    org_id: &str,
    user_id: &str,
) -> Result<Option<EmptyWikiDirKey>, ScratchError> {
    let user_count = state
        .empty_wiki_dirs
        .values()
        .filter(|v| v.user_id == user_id)
        .count();
    let org_count = state
        .empty_wiki_dirs
        .keys()
        .filter(|k| k.org == org_id)
        .count();
    let need_org = org_count >= MAX_EMPTY_WIKI_DIRS_PER_ORG;
    let need_user = user_count >= MAX_EMPTY_WIKI_DIRS_PER_USER;
    let need_global = state.empty_wiki_dirs.len() >= MAX_EMPTY_WIKI_DIRS;
    if !need_org && !need_user && !need_global {
        return Ok(None);
    }
    // Only ever evict the caller's own oldest entry; never evict another user or org.
    // When the org cap is full, the evicted entry must belong to `org_id` to free an org slot.
    let victim = if need_org {
        oldest_matching_key(
            &state.empty_wiki_dirs,
            |k, v| k.org == org_id && v.user_id == user_id,
            |v| v.expires_at,
        )
    } else {
        oldest_matching_key(
            &state.empty_wiki_dirs,
            |_, v| v.user_id == user_id,
            |v| v.expires_at,
        )
    };
    victim.map(Some).ok_or(ScratchError::StorageFull)
}

fn can_fit_dir(state: &VaultState, org_id: &str, user_id: &str) -> bool {
    dir_eviction_victim(state, org_id, user_id).is_ok()
}

fn ensure_dir_room(
    state: &mut VaultState,
    org_id: &str,
    user_id: &str,
) -> Result<(), ScratchError> {
    if let Some(oldest) = dir_eviction_victim(state, org_id, user_id)? {
        state.empty_wiki_dirs.remove(&oldest);
    }
    Ok(())
}

fn alias_eviction_victim(
    state: &VaultState,
    org_id: &str,
    user_id: &str,
) -> Result<Option<PutAliasKey>, ScratchError> {
    let user_count = state
        .put_aliases
        .values()
        .filter(|v| v.user_id == user_id)
        .count();
    let org_count = state
        .put_aliases
        .keys()
        .filter(|k| k.org_id == org_id)
        .count();
    let need_org = org_count >= MAX_PUT_ALIASES_PER_ORG;
    let need_user = user_count >= MAX_PUT_ALIASES_PER_USER;
    let need_global = state.put_aliases.len() >= MAX_PUT_ALIASES;
    if !need_org && !need_user && !need_global {
        return Ok(None);
    }
    // Only ever evict the caller's own oldest entry; never evict another user or org.
    let victim = if need_org {
        oldest_matching_key(
            &state.put_aliases,
            |k, v| k.org_id == org_id && v.user_id == user_id,
            |v| v.expires_at,
        )
    } else {
        oldest_matching_key(
            &state.put_aliases,
            |_, v| v.user_id == user_id,
            |v| v.expires_at,
        )
    };
    victim.map(Some).ok_or(ScratchError::StorageFull)
}

fn can_fit_alias(state: &VaultState, org_id: &str, user_id: &str) -> bool {
    alias_eviction_victim(state, org_id, user_id).is_ok()
}

fn ensure_alias_room(
    state: &mut VaultState,
    org_id: &str,
    user_id: &str,
) -> Result<(), ScratchError> {
    if let Some(oldest) = alias_eviction_victim(state, org_id, user_id)? {
        state.put_aliases.remove(&oldest);
    }
    Ok(())
}

fn oldest_matching_key<K: Clone, V>(
    map: &HashMap<K, V>,
    predicate: impl Fn(&K, &V) -> bool,
    expiry: impl Fn(&V) -> Instant,
) -> Option<K> {
    map.iter()
        .filter(|(k, v)| predicate(k, v))
        .min_by_key(|(_, v)| expiry(v))
        .map(|(k, _)| k.clone())
}
