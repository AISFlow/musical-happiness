//! Bounded in-memory empty Wiki folder markers and short-lived `PUT` creation path
//! aliases for `/dav/vault/**`.
//!
//! Enforces per-`(org_id, user_id)`, per-`org_id`, and global caps without ever evicting
//! another organization's or another user's unexpired entry.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::locks_scratch::{VaultRuntime, VaultState};

/// Maximum remembered empty Wiki page directories across all vaults.
const MAX_EMPTY_WIKI_DIRS: usize = 1_024;

/// Maximum remembered empty Wiki page directories per organization.
const MAX_EMPTY_WIKI_DIRS_PER_ORG: usize = 256;

/// Maximum remembered empty Wiki page directories per `(org_id, user_id)`.
const MAX_EMPTY_WIKI_DIRS_PER_USER: usize = 64;

/// TTL for empty Wiki page directory markers (1 hour).
const EMPTY_WIKI_DIR_TTL: Duration = Duration::from_hours(1);

/// Maximum remembered `PUT` creation path aliases across all vaults.
const MAX_PUT_ALIASES: usize = 2_048;

/// Maximum remembered `PUT` creation path aliases per organization.
const MAX_PUT_ALIASES_PER_ORG: usize = 512;

/// Maximum remembered `PUT` creation path aliases per `(org_id, user_id)`.
const MAX_PUT_ALIASES_PER_USER: usize = 128;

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

/// Owned key for a short-lived `PUT` creation path alias.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct PutAliasKey {
    pub(super) org_id: String,
    pub(super) workspace_id: String,
    pub(super) container_id: String,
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
    /// Marks `page_id` as having an active empty Wiki subfolder (after `MKCOL`).
    ///
    /// Enforces per-user, per-org, and global caps without evicting another user's or
    /// another organization's unexpired marker.
    pub(crate) fn mark_empty_wiki_dir(
        &self,
        org_id: &str,
        workspace_id: &str,
        user_id: &str,
        page_id: &str,
    ) {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.empty_wiki_dirs.retain(|_, v| v.expires_at > now);
        let key = EmptyWikiDirKey {
            org: org_id.to_owned(),
            workspace: workspace_id.to_owned(),
            page: page_id.to_owned(),
        };
        if !state.empty_wiki_dirs.contains_key(&key)
            && !ensure_dir_room(&mut state, org_id, user_id)
        {
            return;
        }
        state.empty_wiki_dirs.insert(
            key,
            EmptyWikiDirEntry {
                user_id: user_id.to_owned(),
                expires_at: now + EMPTY_WIKI_DIR_TTL,
            },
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

    /// Records a short-lived path alias from a client-chosen `PUT` path to `block_id`.
    ///
    /// Enforces per-user, per-org, and global caps without evicting another user's or
    /// another organization's unexpired alias.
    pub(crate) fn record_put_alias(
        &self,
        org_id: &str,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
        rel_path: &str,
        block_id: &str,
    ) {
        let now = Instant::now();
        let mut state = self.state.lock().expect("vault runtime lock poisoned");
        state.put_aliases.retain(|_, v| v.expires_at > now);
        let key = PutAliasKey {
            org_id: org_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            container_id: container_id.to_owned(),
            rel_path: rel_path.to_owned(),
        };
        if !state.put_aliases.contains_key(&key) && !ensure_alias_room(&mut state, org_id, user_id)
        {
            return;
        }
        state.put_aliases.insert(
            key,
            PutAliasEntry {
                block_id: block_id.to_owned(),
                user_id: user_id.to_owned(),
                expires_at: now + PUT_ALIAS_TTL,
            },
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
            .get(&PutAliasKey {
                org_id: org_id.to_owned(),
                workspace_id: workspace_id.to_owned(),
                container_id: container_id.to_owned(),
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

fn ensure_dir_room(state: &mut VaultState, org_id: &str, user_id: &str) -> bool {
    let user_count = state
        .empty_wiki_dirs
        .iter()
        .filter(|(k, v)| k.org == org_id && v.user_id == user_id)
        .count();
    let org_count = state
        .empty_wiki_dirs
        .keys()
        .filter(|k| k.org == org_id)
        .count();
    let need_evict = user_count >= MAX_EMPTY_WIKI_DIRS_PER_USER
        || org_count >= MAX_EMPTY_WIKI_DIRS_PER_ORG
        || state.empty_wiki_dirs.len() >= MAX_EMPTY_WIKI_DIRS;
    if !need_evict {
        return true;
    }
    // Only ever evict the caller's own oldest entry; never evict another user or org.
    if let Some(oldest) = oldest_matching_key(
        &state.empty_wiki_dirs,
        |k, v| k.org == org_id && v.user_id == user_id,
        |v| v.expires_at,
    ) {
        state.empty_wiki_dirs.remove(&oldest);
        return true;
    }
    false
}

fn ensure_alias_room(state: &mut VaultState, org_id: &str, user_id: &str) -> bool {
    let user_count = state
        .put_aliases
        .iter()
        .filter(|(k, v)| k.org_id == org_id && v.user_id == user_id)
        .count();
    let org_count = state
        .put_aliases
        .keys()
        .filter(|k| k.org_id == org_id)
        .count();
    let need_evict = user_count >= MAX_PUT_ALIASES_PER_USER
        || org_count >= MAX_PUT_ALIASES_PER_ORG
        || state.put_aliases.len() >= MAX_PUT_ALIASES;
    if !need_evict {
        return true;
    }
    // Only ever evict the caller's own oldest entry; never evict another user or org.
    if let Some(oldest) = oldest_matching_key(
        &state.put_aliases,
        |k, v| k.org_id == org_id && v.user_id == user_id,
        |v| v.expires_at,
    ) {
        state.put_aliases.remove(&oldest);
        return true;
    }
    false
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
