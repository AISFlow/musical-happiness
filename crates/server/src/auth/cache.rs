//! Revision-pinned caches for sessions, personal API tokens, and shared read tokens.
//!
//! Every entry is pinned to a committed store revision (`AuthRevision`, or
//! `(VisibilityVersion, AuthRevision)` for shared read tokens) and bounded to
//! [`MAX_ENTRIES`] entries per revision slot. Only positive lookups are cached; keys are
//! exclusively SHA-256 digests and [`std::fmt::Debug`] is redacted so credential material
//! never appears in diagnostics.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::RwLock;

use fvoci_model::Session;
use fvoci_store::{AuthRevision, LiveApiToken, SharedContainer, VisibilityVersion};
use sha2::{Digest as _, Sha256};

/// Maximum positive entries kept in one revision slot before clearing on overflow.
const MAX_ENTRIES: usize = 4_096;

/// Combined revision pinning positive shared-link lookups across both visibility tables
/// (`public_links`, `containers`, `workspaces`, `organizations`) and `users.deleted_at`.
pub(super) type SharedRevision = (VisibilityVersion, AuthRevision);

struct Slot<R, K, V> {
    revision: Option<R>,
    entries: HashMap<K, V>,
}

impl<R, K, V> Default for Slot<R, K, V> {
    fn default() -> Self {
        Self {
            revision: None,
            entries: HashMap::new(),
        }
    }
}

struct RevisionCache<R, K, V> {
    slot: RwLock<Slot<R, K, V>>,
}

impl<R, K, V> Default for RevisionCache<R, K, V> {
    fn default() -> Self {
        Self {
            slot: RwLock::default(),
        }
    }
}

impl<R: Copy + Eq, K: Eq + Hash, V: Clone> RevisionCache<R, K, V> {
    fn get<Q>(&self, revision: R, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let slot = self.slot.read().expect("auth cache read lock poisoned");
        if slot.revision != Some(revision) {
            return None;
        }
        slot.entries.get(key).cloned()
    }

    fn insert(&self, revision: R, key: K, value: V) {
        let mut slot = self.slot.write().expect("auth cache write lock poisoned");
        if slot.revision != Some(revision) {
            slot.entries = HashMap::new();
            slot.revision = Some(revision);
        } else if slot.entries.len() >= MAX_ENTRIES && !slot.entries.contains_key(&key) {
            slot.entries = HashMap::new();
        }
        slot.entries.insert(key, value);
    }
}

/// Revision-exact credential caches shared by [`super::Authenticator`] clones.
#[derive(Default)]
pub(super) struct AuthCache {
    sessions: RevisionCache<AuthRevision, String, Session>,
    api_tokens: RevisionCache<AuthRevision, String, LiveApiToken>,
    shared: RevisionCache<SharedRevision, [u8; 32], SharedContainer>,
}

impl fmt::Debug for AuthCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthCache").finish_non_exhaustive()
    }
}

impl AuthCache {
    pub(super) fn get_session(
        &self,
        revision: AuthRevision,
        token_digest: &str,
    ) -> Option<Session> {
        self.sessions.get(revision, token_digest)
    }

    pub(super) fn insert_session(
        &self,
        revision: AuthRevision,
        token_digest: String,
        session: Session,
    ) {
        self.sessions.insert(revision, token_digest, session);
    }

    pub(super) fn get_api_token(
        &self,
        revision: AuthRevision,
        token_digest: &str,
    ) -> Option<LiveApiToken> {
        self.api_tokens.get(revision, token_digest)
    }

    pub(super) fn insert_api_token(
        &self,
        revision: AuthRevision,
        token_digest: String,
        token: LiveApiToken,
    ) {
        self.api_tokens.insert(revision, token_digest, token);
    }

    pub(super) fn get_shared(
        &self,
        revision: SharedRevision,
        container_id: &str,
        read_token: &str,
    ) -> Option<SharedContainer> {
        let digest = shared_token_digest(container_id, read_token);
        self.shared.get(revision, &digest)
    }

    pub(super) fn insert_shared(
        &self,
        revision: SharedRevision,
        container_id: &str,
        read_token: &str,
        shared: SharedContainer,
    ) {
        let digest = shared_token_digest(container_id, read_token);
        self.shared.insert(revision, digest, shared);
    }
}

/// Length-prefixed SHA-256 digest of `(container_id, read_token)` so raw read tokens are
/// never stored in cache keys or diagnostics and distinct pairs cannot collide by framing.
fn shared_token_digest(container_id: &str, read_token: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    let container_len = u64::try_from(container_id.len()).unwrap_or(u64::MAX);
    hasher.update(container_len.to_le_bytes());
    hasher.update(container_id.as_bytes());
    let token_len = u64::try_from(read_token.len()).unwrap_or(u64::MAX);
    hasher.update(token_len.to_le_bytes());
    hasher.update(read_token.as_bytes());
    hasher.finalize().into()
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<AuthCache>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_token_digest_is_domain_separated_and_debug_is_redacted() {
        assert_ne!(
            shared_token_digest("ab", "c"),
            shared_token_digest("a", "bc"),
            "length prefix prevents concatenation ambiguity"
        );
        assert_eq!(
            shared_token_digest("board-1", "secret-token"),
            shared_token_digest("board-1", "secret-token"),
            "digest is deterministic"
        );
        let cache = AuthCache::default();
        let debug = format!("{cache:?}");
        assert_eq!(debug, "AuthCache { .. }", "cache debug hides internal keys");
    }

    #[test]
    fn revision_cache_evicts_on_revision_change_and_bounds_slot_size() {
        let cache: RevisionCache<u64, String, usize> = RevisionCache::default();
        cache.insert(1, "k1".to_owned(), 10);
        assert_eq!(cache.get(1, "k1"), Some(10), "same revision hits");
        assert_eq!(
            cache.get(2, "k1"),
            None,
            "newer revision misses immediately"
        );

        for i in 0..=MAX_ENTRIES {
            cache.insert(2, format!("k{i}"), i);
        }
        let len = cache.slot.read().expect("lock").entries.len();
        assert!(
            len <= MAX_ENTRIES,
            "slot length {len} must stay within MAX_ENTRIES ({MAX_ENTRIES})"
        );
        assert_eq!(
            cache.get(2, &format!("k{MAX_ENTRIES}")),
            Some(MAX_ENTRIES),
            "newest entry survives overflow reset"
        );
    }
}
