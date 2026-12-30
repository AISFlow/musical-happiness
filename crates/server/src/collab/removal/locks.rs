//! The locks of a container that a deletion and the work on its documents take: a gate
//! of its documents and a lock of its structure, each kept only while somebody holds or
//! waits for it.

use std::collections::BTreeSet;
use std::sync::Arc;

use fvoci_store::Tenant;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

use super::super::Collab;
use crate::app::App;

/// Keeps a structural store mutation on one side of a document deletion for the touched
/// container(s): structure locks are acquired before document gates, in sorted
/// `container_id` order, and never called while a document gate or slot is already held.
#[derive(Debug)]
#[must_use = "the gates are let go when this is dropped"]
pub(crate) struct StructureChange {
    _structures: Vec<ContainerReadGuard>,
    _held: Vec<ContainerReadGuard>,
}

#[derive(Debug, Clone, Copy)]
enum LockMap {
    Gates,
    Structures,
}

impl LockMap {
    fn of(self, inner: &super::super::Inner) -> &std::sync::Mutex<super::super::ContainerLocks> {
        match self {
            Self::Gates => &inner.gates,
            Self::Structures => &inner.structures,
        }
    }
}

/// Tracks one reference to a per-container [`RwLock`] and removes its map entry on drop
/// when no other caller holds or waits on that key: the reference is let go while the
/// map mutex is held, and the entry goes if the map's is then the only one.
#[derive(Debug)]
pub(super) struct TrackedLock {
    inner: Arc<super::super::Inner>,
    which: LockMap,
    key: (Tenant, String),
    /// `None` only once [`Drop::drop`] has let it go, under the map mutex.
    lock: Option<Arc<RwLock<()>>>,
}

impl TrackedLock {
    fn lock(&self) -> Arc<RwLock<()>> {
        Arc::clone(
            self.lock
                .as_ref()
                .expect("the lock is held until the tracked lock is dropped"),
        )
    }

    pub(super) async fn read_owned(self) -> ContainerReadGuard {
        let guard = self.lock().read_owned().await;
        ContainerReadGuard {
            _guard: guard,
            _tracked: self,
        }
    }

    pub(super) async fn write_owned(self) -> ContainerWriteGuard {
        let guard = self.lock().write_owned().await;
        ContainerWriteGuard {
            _guard: guard,
            _tracked: self,
        }
    }
}

impl Drop for TrackedLock {
    fn drop(&mut self) {
        let mut map = self
            .which
            .of(&self.inner)
            .lock()
            .expect("container locks are not poisoned");
        // Let go under the map mutex, not after it: a holder that ends at the same
        // moment would count this reference while it waits to be dropped, and each of
        // the two would leave the entry to the other.
        drop(self.lock.take());
        // The map's reference alone: nobody else holds or waits on this `RwLock`, and
        // nobody can clone it out of the map while `map` is locked.
        if map
            .get(&self.key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            map.remove(&self.key);
        }
    }
}

/// Self-pruning read guard for a container gate or structure lock; `_guard` drops before
/// `_tracked` in declaration order so the `RwLock` permit is released first.
#[derive(Debug)]
pub(in crate::collab) struct ContainerReadGuard {
    _guard: OwnedRwLockReadGuard<()>,
    _tracked: TrackedLock,
}

/// Self-pruning write guard for a container gate or structure lock; `_guard` drops
/// before `_tracked` in declaration order so the `RwLock` permit is released first.
#[derive(Debug)]
pub(super) struct ContainerWriteGuard {
    _guard: OwnedRwLockWriteGuard<()>,
    _tracked: TrackedLock,
}

impl Collab {
    /// Hold only around direct store writes on `container_id`, never around another
    /// collab operation or while holding a document gate: a deletion waiting for the
    /// gate would hold the second read back.
    pub(crate) async fn changing_structure(
        &self,
        app: &App,
        container_id: &str,
    ) -> StructureChange {
        let tenant = app.store().tenant();
        let structure = self.structure(tenant, container_id).read_owned().await;
        let gate = self.reading(tenant, container_id).await;
        StructureChange {
            _structures: vec![structure],
            _held: vec![gate],
        }
    }

    /// Hold around direct store writes spanning multiple containers, acquiring structure
    /// locks and then document gates in sorted `container_id` order.
    pub(crate) async fn changing_structures<I, S>(
        &self,
        app: &App,
        container_ids: I,
    ) -> StructureChange
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let tenant = app.store().tenant();
        let sorted: BTreeSet<String> = container_ids
            .into_iter()
            .map(|id| id.as_ref().to_owned())
            .collect();
        let mut structures = Vec::with_capacity(sorted.len());
        for id in &sorted {
            structures.push(self.structure(tenant, id).read_owned().await);
        }
        let held = self.reading_many(tenant, &sorted).await;
        StructureChange {
            _structures: structures,
            _held: held,
        }
    }

    fn tracked_lock(&self, which: LockMap, tenant: Tenant, container_id: &str) -> TrackedLock {
        debug_assert!(
            !container_id.is_empty(),
            "container lock key requires a non-empty container_id"
        );
        let key = (tenant, container_id.to_owned());
        let lock = {
            let mut map = which
                .of(&self.inner)
                .lock()
                .expect("container locks are not poisoned");
            Arc::clone(map.entry(key.clone()).or_default())
        };
        TrackedLock {
            inner: Arc::clone(&self.inner),
            which,
            key,
            lock: Some(lock),
        }
    }

    /// The gate of a container's documents: document work reads it, a deletion writes
    /// it. Neither organizations nor unrelated containers wait for each other's
    /// deletions.
    pub(super) fn gate(&self, tenant: Tenant, container_id: &str) -> TrackedLock {
        self.tracked_lock(LockMap::Gates, tenant, container_id)
    }

    /// The structure lock of a container: `changing_structure` reads it and the
    /// `Deletion::Block` fast-path writes it so a room-bearing block cannot move under a
    /// non-room block between the fast-path check and the deletion.
    pub(super) fn structure(&self, tenant: Tenant, container_id: &str) -> TrackedLock {
        self.tracked_lock(LockMap::Structures, tenant, container_id)
    }

    /// Taken before any slot of the container, never while one is held.
    pub(in crate::collab) async fn reading(
        &self,
        tenant: Tenant,
        container_id: &str,
    ) -> ContainerReadGuard {
        self.gate(tenant, container_id).read_owned().await
    }

    /// Acquires read gates for `container_ids` in their `BTreeSet` order.
    pub(in crate::collab) async fn reading_many(
        &self,
        tenant: Tenant,
        container_ids: &BTreeSet<String>,
    ) -> Vec<ContainerReadGuard> {
        let mut guards = Vec::with_capacity(container_ids.len());
        for id in container_ids {
            guards.push(self.reading(tenant, id).await);
        }
        guards
    }

    pub(super) async fn writing(
        &self,
        tenant: Tenant,
        container_ids: &[String],
    ) -> Vec<ContainerWriteGuard> {
        let sorted: BTreeSet<&str> = container_ids.iter().map(String::as_str).collect();
        let mut guards = Vec::with_capacity(sorted.len());
        for id in sorted {
            guards.push(self.gate(tenant, id).write_owned().await);
        }
        guards
    }
}
