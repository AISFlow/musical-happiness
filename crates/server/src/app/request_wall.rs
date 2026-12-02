//! Revision-pinned request wall caches for workspace entry, API token reach, and container
//! access.
//!
//! Only positive authorizations are cached:
//! - `WorkspaceAccess`: pinned to `(VisibilityVersion(Every), AuthRevision)`.
//! - `TokenReach`: pinned per organization to `(VisibilityVersion(Org), AuthRevision)`.
//! - `ContainerAccess`: pinned per organization to `(VisibilityVersion(Org), ContainerRevision)`
//!   and only when `access.grant.sees()` and `!access.container.is_builtin`.
//!
//! Negative lookups (`None` or `Grant::NONE`) are never cached, preserving the
//! anti-enumeration invariant that probing hidden vs absent identifiers takes the exact
//! same store read path.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::RwLock;

use fvoci_store::{
    AuthRevision, ContainerRevision, Store, StoreError, TokenReach, VisibilityScope,
    VisibilityVersion, WorkspaceAccess,
};

use super::ContainerAccess;

/// Maximum positive entries kept in a single revision slot before resetting on overflow.
const MAX_ENTRIES: usize = 4_096;

/// Maximum organization slots kept in per-organization maps before resetting on overflow.
const MAX_ORG_SLOTS: usize = 4_096;

/// Revision pinning global `resolve_workspace` entries across visibility tables and
/// `users.password_hash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkspaceRevision {
    visibility: VisibilityVersion,
    auth: AuthRevision,
}

impl WorkspaceRevision {
    fn cacheable(self) -> bool {
        self.visibility.cacheable() && self.auth.cacheable()
    }
}

/// Revision pinning per-organization `ContainerAccess` entries across visibility tables
/// and container metadata writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ContainerWallRevision {
    visibility: VisibilityVersion,
    containers: ContainerRevision,
}

impl ContainerWallRevision {
    pub(super) fn cacheable(self) -> bool {
        self.visibility.cacheable() && self.containers.cacheable()
    }

    fn scope(self) -> VisibilityScope {
        self.visibility.scope()
    }
}

/// Revision pinning per-organization `api_token_reach` entries across `organizations` and
/// `api_token_workspaces`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TokenReachRevision {
    visibility: VisibilityVersion,
    auth: AuthRevision,
}

impl TokenReachRevision {
    fn cacheable(self) -> bool {
        self.visibility.cacheable() && self.auth.cacheable()
    }

    fn scope(self) -> VisibilityScope {
        self.visibility.scope()
    }
}

/// Borrowable two-string cache key allowing zero-allocation lookups via `(&str, &str)`.
trait Pair {
    fn pair(&self) -> (&str, &str);
}

impl PartialEq for dyn Pair + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.pair() == other.pair()
    }
}

impl Eq for dyn Pair + '_ {}

impl Hash for dyn Pair + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pair().hash(state);
    }
}

impl Pair for (&str, &str) {
    fn pair(&self) -> (&str, &str) {
        *self
    }
}

#[derive(Clone)]
struct PairKey(String, String);

impl PairKey {
    fn new(first: &str, second: &str) -> Self {
        Self(first.to_owned(), second.to_owned())
    }
}

impl Pair for PairKey {
    fn pair(&self) -> (&str, &str) {
        (&self.0, &self.1)
    }
}

impl PartialEq for PairKey {
    fn eq(&self, other: &Self) -> bool {
        self.pair() == other.pair()
    }
}

impl Eq for PairKey {}

impl Hash for PairKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pair().hash(state);
    }
}

impl<'a> Borrow<dyn Pair + 'a> for PairKey {
    fn borrow(&self) -> &(dyn Pair + 'a) {
        self
    }
}

struct Slot<R, V> {
    revision: Option<R>,
    entries: HashMap<PairKey, V>,
}

impl<R, V> Default for Slot<R, V> {
    fn default() -> Self {
        Self {
            revision: None,
            entries: HashMap::new(),
        }
    }
}

impl<R: Copy + Eq, V: Clone> Slot<R, V> {
    fn get(&self, revision: R, first: &str, second: &str) -> Option<V> {
        if self.revision != Some(revision) {
            return None;
        }
        let lookup: &dyn Pair = &(first, second);
        self.entries.get(lookup).cloned()
    }

    fn insert(&mut self, revision: R, first: &str, second: &str, value: V) {
        if self.revision == Some(revision) {
            let lookup: &dyn Pair = &(first, second);
            if self.entries.len() >= MAX_ENTRIES && !self.entries.contains_key(lookup) {
                self.entries = HashMap::new();
            }
        } else {
            self.entries = HashMap::new();
            self.revision = Some(revision);
        }
        self.entries.insert(PairKey::new(first, second), value);
    }
}

struct ScopedSlots<R, V> {
    slots: RwLock<HashMap<VisibilityScope, Slot<R, V>>>,
}

impl<R, V> Default for ScopedSlots<R, V> {
    fn default() -> Self {
        Self {
            slots: RwLock::default(),
        }
    }
}

impl<R: Copy + Eq, V: Clone> ScopedSlots<R, V> {
    fn get(&self, scope: VisibilityScope, revision: R, first: &str, second: &str) -> Option<V> {
        let slots = self.slots.read().expect("request wall read lock poisoned");
        slots.get(&scope)?.get(revision, first, second)
    }

    fn insert(&self, scope: VisibilityScope, revision: R, first: &str, second: &str, value: V) {
        let mut slots = self
            .slots
            .write()
            .expect("request wall write lock poisoned");
        if slots.len() >= MAX_ORG_SLOTS && !slots.contains_key(&scope) {
            slots.clear();
        }
        slots
            .entry(scope)
            .or_default()
            .insert(revision, first, second, value);
    }
}

/// Revision-exact authorization cache backing workspace entry and container access.
pub(super) struct RequestWall {
    unscoped_store: Store,
    workspaces: RwLock<Slot<WorkspaceRevision, WorkspaceAccess>>,
    containers: ScopedSlots<ContainerWallRevision, ContainerAccess>,
    token_reaches: ScopedSlots<TokenReachRevision, TokenReach>,
}

impl fmt::Debug for RequestWall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestWall").finish_non_exhaustive()
    }
}

impl RequestWall {
    /// Creates a request wall bound to an unscoped handle (`Tenant::Unset`) of the store.
    pub(super) fn new(unscoped_store: Store) -> Self {
        Self {
            unscoped_store,
            workspaces: RwLock::default(),
            containers: ScopedSlots::default(),
            token_reaches: ScopedSlots::default(),
        }
    }

    /// Resolves `(user_id, workspace_id)` via `Store::resolve_workspace`, reusing positive
    /// lookups pinned to `(VisibilityVersion(Every), AuthRevision)`.
    pub(super) async fn resolve_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceAccess>, StoreError> {
        let revision = self.workspace_revision().await;
        if revision.cacheable()
            && let Some(cached) = self.get_workspace(revision, user_id, workspace_id)
        {
            return Ok(Some(cached));
        }
        let found = self
            .unscoped_store
            .resolve_workspace(user_id, workspace_id)
            .await?;
        if let Some(ref access) = found
            && revision.cacheable()
            && self.workspace_revision().await == revision
        {
            self.insert_workspace(revision, user_id, workspace_id, access.clone());
        }
        Ok(found)
    }

    /// Resolves `(token_id, workspace_id)` reach inside `org_store`'s organization, reusing
    /// positive lookups pinned to `(VisibilityVersion(Org), AuthRevision)`.
    pub(super) async fn api_token_reach(
        &self,
        org_store: &Store,
        token_id: &str,
        workspace_id: &str,
    ) -> Result<Option<TokenReach>, StoreError> {
        if org_store.tenant().org_id().is_none() {
            return org_store.api_token_reach(token_id, workspace_id).await;
        }
        let revision = self.token_reach_revision(org_store).await;
        if revision.cacheable()
            && let Some(cached) =
                self.token_reaches
                    .get(revision.scope(), revision, token_id, workspace_id)
        {
            return Ok(Some(cached));
        }
        let found = org_store.api_token_reach(token_id, workspace_id).await?;
        if let Some(reach) = found
            && revision.cacheable()
            && self.token_reach_revision(org_store).await == revision
        {
            self.token_reaches
                .insert(revision.scope(), revision, token_id, workspace_id, reach);
        }
        Ok(found)
    }

    /// Reads the per-organization container-access revision for `org_store`.
    pub(super) async fn container_revision(&self, org_store: &Store) -> ContainerWallRevision {
        ContainerWallRevision {
            visibility: org_store.visibility_version().await,
            containers: org_store.container_revision().await,
        }
    }

    /// Whether global authentication revisions are currently settled and cacheable.
    pub(super) async fn auth_cacheable(&self) -> bool {
        self.unscoped_store.auth_revision().await.cacheable()
    }

    /// Returns a cached positive [`ContainerAccess`] for `(user_id, container_id)` at
    /// `revision`, if present.
    pub(super) fn get_container(
        &self,
        revision: ContainerWallRevision,
        user_id: &str,
        container_id: &str,
    ) -> Option<ContainerAccess> {
        self.containers
            .get(revision.scope(), revision, user_id, container_id)
    }

    /// Stores a positive [`ContainerAccess`] grant at `revision`.
    pub(super) fn insert_container(
        &self,
        revision: ContainerWallRevision,
        user_id: &str,
        container_id: &str,
        access: ContainerAccess,
    ) {
        self.containers
            .insert(revision.scope(), revision, user_id, container_id, access);
    }

    async fn workspace_revision(&self) -> WorkspaceRevision {
        WorkspaceRevision {
            visibility: self.unscoped_store.every_visibility_version().await,
            auth: self.unscoped_store.auth_revision().await,
        }
    }

    async fn token_reach_revision(&self, org_store: &Store) -> TokenReachRevision {
        TokenReachRevision {
            visibility: org_store.visibility_version().await,
            auth: org_store.auth_revision().await,
        }
    }

    fn get_workspace(
        &self,
        revision: WorkspaceRevision,
        user_id: &str,
        workspace_id: &str,
    ) -> Option<WorkspaceAccess> {
        self.workspaces
            .read()
            .expect("workspace wall read lock poisoned")
            .get(revision, user_id, workspace_id)
    }

    fn insert_workspace(
        &self,
        revision: WorkspaceRevision,
        user_id: &str,
        workspace_id: &str,
        access: WorkspaceAccess,
    ) {
        self.workspaces
            .write()
            .expect("workspace wall write lock poisoned")
            .insert(revision, user_id, workspace_id, access);
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RequestWall>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_evicts_on_revision_change_and_bounds_entries() {
        let mut slot: Slot<u64, usize> = Slot::default();
        slot.insert(1, "user-a", "ws-1", 42);
        assert_eq!(slot.get(1, "user-a", "ws-1"), Some(42), "exact hit");
        assert_eq!(slot.get(2, "user-a", "ws-1"), None, "stale revision misses");

        for i in 0..=MAX_ENTRIES {
            slot.insert(2, "user-a", &format!("ws-{i}"), i);
        }
        assert!(
            slot.entries.len() <= MAX_ENTRIES,
            "slot stays bounded at {MAX_ENTRIES}"
        );
        assert_eq!(
            slot.get(2, "user-a", &format!("ws-{MAX_ENTRIES}")),
            Some(MAX_ENTRIES),
            "newest insert retained"
        );
    }

    #[test]
    fn pair_key_hashing_and_equality_match_borrowed_lookup() {
        let mut map: HashMap<PairKey, usize> = HashMap::new();
        map.insert(PairKey::new("ab", "c"), 1);
        map.insert(PairKey::new("a", "bc"), 2);
        let first: &dyn Pair = &("ab", "c");
        let second: &dyn Pair = &("a", "bc");
        let absent: &dyn Pair = &("a", "b");
        assert_eq!(map.get(first), Some(&1), "first pair");
        assert_eq!(map.get(second), Some(&2), "second pair");
        assert_eq!(map.get(absent), None, "absent pair");
    }
}
