//! Trash snapshots include pending edits, and no document work crosses deletion.

mod locks;

use std::collections::HashSet;
use std::future::Future;
#[cfg(feature = "test-util")]
use std::sync::Arc;

#[cfg(feature = "test-util")]
use tokio::sync::Notify;

use super::{Collab, place};
use crate::app::App;
use crate::error::AppError;

/// What a deletion takes to the trash, read while the tree of cards and pages cannot
/// change.
#[derive(Debug)]
pub(crate) enum Deletion {
    /// A block and its descendants, at any depth.
    Block(String),
    /// Multiple blocks on one container and their descendants, at any depth. Of the
    /// identifiers, only those of blocks on `container_id` are taken: one of another
    /// container is the store's to refuse.
    Blocks {
        container_id: String,
        block_ids: Vec<String>,
    },
    /// Every card of these boards, and every page of these wikis.
    Containers(Vec<String>),
}

impl Collab {
    /// Writes pending bodies before the trash snapshot, then closes the deleted rooms.
    /// The task owns the entire operation even when its HTTP caller goes away.
    pub(crate) async fn remove<T, W, F>(
        &self,
        app: &App,
        deletion: Deletion,
        remove: W,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        W: FnOnce(App) -> F + Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        self.remove_as_told(app, deletion, remove, None).await
    }

    /// [`Self::remove`] for a deletion whose store write may keep some of its cards, as
    /// it finds them under the board's lock: `deleted` gives, of what `remove` returns,
    /// every block it did delete (the cards below those it names among them), and only
    /// their rooms are closed. The others keep their editors; what their documents held
    /// is written to them before, as to every card of the deletion.
    pub(crate) async fn remove_some<T, W, F>(
        &self,
        app: &App,
        deletion: Deletion,
        remove: W,
        deleted: fn(&T) -> HashSet<&str>,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        W: FnOnce(App) -> F + Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        self.remove_as_told(app, deletion, remove, Some(deleted))
            .await
    }

    async fn remove_as_told<T, W, F>(
        &self,
        app: &App,
        deletion: Deletion,
        remove: W,
        deleted: Option<fn(&T) -> HashSet<&str>>,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        W: FnOnce(App) -> F + Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        let (collab, scoped) = (self.clone(), app.clone());
        app.spawn_tracked(
            async move { collab.remove_held(&scoped, deletion, remove, deleted).await },
        )
        .await
        .map_err(|error| AppError::internal(format_args!("the document deletion ended: {error}")))?
    }

    /// Pauses the next deletion at `stage` until the second is notified; the first is
    /// notified when it gets there. For the tests of what happens meanwhile.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn pause_next_deletion(&self, stage: DeletionStage) -> (Arc<Notify>, Arc<Notify>) {
        let (waiting, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self
            .inner
            .deletion_pause
            .lock()
            .expect("the deletion pause is not poisoned") =
            Some((stage, Arc::clone(&waiting), Arc::clone(&go)));
        (waiting, go)
    }

    /// Returns `(gates_len, structures_len, has_empty_container_key)` across `gates`,
    /// `structures`, and `slots` for lock-pruning and key-hygiene tests.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn lock_and_slot_stats(&self) -> (usize, usize, bool) {
        let gates = self.inner.gates.lock().expect("gates");
        let structures = self.inner.structures.lock().expect("structures");
        let slots = self.inner.slots.lock().expect("slots");
        let has_empty = gates.keys().any(|(_, c)| c.is_empty())
            || structures.keys().any(|(_, c)| c.is_empty())
            || slots.values().any(|(c, _)| c.is_empty());
        (gates.len(), structures.len(), has_empty)
    }

    #[cfg(feature = "test-util")]
    async fn paused_at(&self, stage: DeletionStage) {
        let pause = {
            let mut pause = self
                .inner
                .deletion_pause
                .lock()
                .expect("the deletion pause is not poisoned");
            pause
                .take_if(|(at, _, _)| *at == stage)
                .map(|(_, waiting, go)| (waiting, go))
        };
        if let Some((waiting, go)) = pause {
            waiting.notify_one();
            go.notified().await;
        }
    }

    async fn remove_held<T, W, F>(
        &self,
        app: &App,
        deletion: Deletion,
        remove: W,
        deleted: Option<fn(&T) -> HashSet<&str>>,
    ) -> Result<T, AppError>
    where
        W: FnOnce(App) -> F,
        F: Future<Output = Result<T, AppError>>,
    {
        let tenant = app.store().tenant();
        let container_ids = match &deletion {
            Deletion::Block(block_id) => {
                let Some(container_id) = app.store().find_block_container_id(block_id).await?
                else {
                    return remove(app.clone()).await;
                };
                // Serialize the fast-path check and removal with `changing_structure` on
                // this container so a unit/card cannot move under a chapter/comment
                // between checking `cards` and deleting the subtree, without waiting on
                // open document work when no room-bearing block is involved.
                let structure = self.structure(tenant, &container_id).write_owned().await;
                if deletion.cards(app).await?.is_empty() {
                    let removed = remove(app.clone()).await;
                    drop(structure);
                    return removed;
                }
                drop(structure);
                vec![container_id]
            }
            Deletion::Blocks { container_id, .. } => {
                let structure = self.structure(tenant, container_id).write_owned().await;
                if deletion.cards(app).await?.is_empty() {
                    let removed = remove(app.clone()).await;
                    drop(structure);
                    return removed;
                }
                drop(structure);
                vec![container_id.clone()]
            }
            Deletion::Containers(ids) => ids.clone(),
        };
        let documents = self.writing(tenant, &container_ids).await;
        let card_ids = deletion.cards(app).await?;
        self.write_deleted(app, &card_ids).await;
        #[cfg(feature = "test-util")]
        self.paused_at(DeletionStage::BeforeRemoving).await;
        let result = remove(app.clone()).await?;
        // Only the rooms of the cards the write deleted: one it kept keeps its editors.
        let card_ids: Vec<String> = match deleted {
            Some(deleted) => {
                let gone = deleted(&result);
                card_ids
                    .into_iter()
                    .filter(|id| gone.contains(id.as_str()))
                    .collect()
            }
            None => card_ids,
        };
        // Mark and detach the old rooms before new document work can begin. A restored
        // card may open a new room while the old connections are still being told.
        let rooms = self.detach_deleted_rooms(app, &card_ids);
        for card_id in &card_ids {
            if let Some(mut slot) = self.existing_slot(app, card_id).await {
                self.forget(&mut slot).await;
                self.retire(&mut slot);
            }
        }
        drop(documents);
        #[cfg(feature = "test-util")]
        self.paused_at(DeletionStage::AfterRemoving).await;
        self.finish_deleted_rooms(rooms).await;
        Ok(result)
    }

    /// Writes to the cards about to be deleted what their documents hold and they do
    /// not. What cannot be written stays in the log, and the card restored opens with
    /// it; so does all of it if the store cannot say which logs are not written.
    async fn write_deleted(&self, app: &App, card_ids: &[String]) {
        let open = self.open_among(app, card_ids);
        let pending = match app.store().with_unwritten_bodies(card_ids).await {
            Ok(unwritten) => merged(open, unwritten),
            Err(error) => {
                tracing::error!(%error, "cannot find the deleted cards' unwritten logs; those closed keep them");
                open
            }
        };
        for card_id in &pending {
            let container_id = match self.slot_container_id(app, card_id).await {
                Ok(Some(container_id)) => container_id,
                Ok(None) => continue,
                Err(error) => {
                    tracing::error!(%error, card_id, "cannot find a deleted card's container; its log keeps it");
                    continue;
                }
            };
            let mut slot = self.slot_in(app, card_id, &container_id).await;
            if let Err(error) = self
                .write_pending(app, card_id, &mut slot, super::whole::DueVersion::Keep)
                .await
            {
                tracing::error!(%error, card_id, "cannot write a deleted card's body; its log keeps it");
            }
            self.retire(&mut slot);
        }
    }

    /// Those of `card_ids` whose document may hold what the card does not: open here,
    /// or with a log not written to the card, found in one query. The open ones are
    /// read first: a document that closes between the two without writing its body
    /// leaves its log for the query.
    async fn pending_among(&self, app: &App, card_ids: &[String]) -> Result<Vec<String>, AppError> {
        let open = self.open_among(app, card_ids);
        let unwritten = app.store().with_unwritten_bodies(card_ids).await?;
        Ok(merged(open, unwritten))
    }

    /// Those of `card_ids` that have a slot here: a document open, or closed for a while.
    fn open_among(&self, app: &App, card_ids: &[String]) -> Vec<String> {
        let tenant = app.store().tenant();
        let slots = self.inner.slots.lock().expect("the slots are not poisoned");
        card_ids
            .iter()
            .filter(|id| slots.contains_key(&place::key_of(tenant, id)))
            .cloned()
            .collect()
    }

    /// [`Self::write_body`] for many cards: of those that may hold something unwritten
    /// only, found at once, so a board of cards nobody edits costs one query. Whether
    /// any did.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::write_body`], and the store's.
    pub(crate) async fn write_bodies(&self, app: &App, ids: &[String]) -> Result<bool, AppError> {
        let pending = self.pending_among(app, ids).await?;
        for card_id in &pending {
            self.write_body(app, card_id).await?;
        }
        Ok(!pending.is_empty())
    }
}

/// The cards of both lists, each once.
fn merged(open: Vec<String>, unwritten: Vec<String>) -> Vec<String> {
    let mut pending: Vec<String> = open.into_iter().chain(unwritten).collect();
    pending.sort();
    pending.dedup();
    pending
}

/// Where a deletion is paused for a test ([`Collab::pause_next_deletion`]).
#[cfg(feature = "test-util")]
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletionStage {
    /// The bodies are written, the gate is held, the store has not deleted yet.
    BeforeRemoving,
    /// The store deleted and the rooms are detached; the gate is let go and the
    /// rooms' members are not told yet.
    AfterRemoving,
}

/// A deletion paused at a stage: told when it gets there, and waiting to go on.
#[cfg(feature = "test-util")]
pub(super) type DeletionPause = (DeletionStage, Arc<Notify>, Arc<Notify>);

impl Deletion {
    async fn cards(&self, app: &App) -> Result<Vec<String>, AppError> {
        let mut cards = Vec::new();
        match self {
            Self::Block(id) => {
                // Deleted meanwhile: deleting it again takes nothing along.
                let root = match app.store().get_block(id).await {
                    Ok(root) => root,
                    Err(error) if error.is_not_found() => return Ok(cards),
                    Err(error) => return Err(error.into()),
                };
                let mut blocks = app.store().get_blocks_below(id).await?;
                blocks.push(root);
                cards.extend(
                    blocks
                        .into_iter()
                        .filter(|block| block.block_type.has_room())
                        .map(|block| block.id),
                );
            }
            Self::Blocks {
                container_id,
                block_ids,
            } => {
                for id in block_ids {
                    let root = match app.store().get_block(id).await {
                        Ok(root) => root,
                        Err(error) if error.is_not_found() => continue,
                        Err(error) => return Err(error.into()),
                    };
                    // A block of another container is none of this deletion's, which
                    // refuses it: its documents are under that container's gate, which
                    // is not held, and nothing of them is written or closed.
                    if root.container_id != *container_id {
                        continue;
                    }
                    let mut blocks = app.store().get_blocks_below(id).await?;
                    blocks.push(root);
                    cards.extend(
                        blocks
                            .into_iter()
                            .filter(|block| {
                                block.container_id == *container_id && block.block_type.has_room()
                            })
                            .map(|block| block.id),
                    );
                }
            }
            Self::Containers(ids) => {
                cards = app.store().room_block_ids_of_containers(ids).await?;
            }
        }
        cards.sort();
        cards.dedup();
        Ok(cards)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fvoci_model::new_id;
    use fvoci_store::Tenant;

    use super::Collab;
    use crate::collab::worker::WorkerCommand;
    use crate::config::collab::CollabSettings;

    fn test_collab() -> Collab {
        let settings = CollabSettings {
            worker_command: Some(WorkerCommand {
                program: std::path::PathBuf::from("/bin/true"),
                args: Vec::new(),
            }),
            ..CollabSettings::default()
        };
        Collab::new(&settings).expect("collab")
    }

    #[tokio::test]
    async fn container_gate_and_structure_maps_prune_when_guards_and_cancelled_waiters_drop() {
        let collab = test_collab();
        let tenant = Tenant::System;
        let c1 = new_id();
        let c2 = new_id();

        let r1 = collab.reading(tenant, &c1).await;
        let r2 = collab.reading(tenant, &c1).await;
        let s1 = collab.structure(tenant, &c1).read_owned().await;
        let w2 = collab.writing(tenant, std::slice::from_ref(&c2)).await;

        assert_eq!(collab.inner.gates.lock().expect("gates").len(), 2);
        assert_eq!(collab.inner.structures.lock().expect("structures").len(), 1);

        // Start and cancel a waiter while `w2` holds the write lock on `c2`.
        let cancelled = tokio::time::timeout(
            std::time::Duration::from_millis(5),
            collab.reading(tenant, &c2),
        )
        .await;
        assert!(cancelled.is_err(), "read waiter must block behind write");

        drop(r1);
        assert_eq!(
            collab.inner.gates.lock().expect("gates").len(),
            2,
            "c1 gate remains while r2 still holds it"
        );
        drop(r2);
        assert_eq!(
            collab.inner.gates.lock().expect("gates").len(),
            1,
            "c1 gate pruned once last reader drops"
        );
        drop(w2);
        assert!(
            collab.inner.gates.lock().expect("gates").is_empty(),
            "c2 gate pruned even after a cancelled waiter"
        );
        drop(s1);
        assert!(
            collab
                .inner
                .structures
                .lock()
                .expect("structures")
                .is_empty(),
            "c1 structure lock pruned once last guard drops"
        );
    }

    /// How many gates are taken and let go together, and by how many holders each: the
    /// entry of a gate was left behind only when two of its holders ended within the
    /// same few instructions. That takes holders that run at the same time, so the test
    /// is sure to tell only with more cores than holders: with fewer (it did with two)
    /// it passes with the fault in as well, and waits without holding the cores.
    const ROUNDS: usize = 100;
    const HOLDERS: usize = 4;

    #[test]
    fn a_gate_is_forgotten_when_its_holders_let_go_at_the_same_moment() {
        let collab = test_collab();
        let containers: Vec<String> = (0..ROUNDS).map(|_| new_id()).collect();
        // The holders of a round wait for it in a loop, not asleep: woken from a sleep
        // they would end one after the other. With no more cores than holders, or an
        // unknown number of them, the loop gives its core away.
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let wait: fn() = if cores > HOLDERS {
            std::hint::spin_loop
        } else {
            std::thread::yield_now
        };
        let (holding, begun) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..HOLDERS {
                scope.spawn(|| {
                    for (round, container) in containers.iter().enumerate() {
                        let held = collab.gate(Tenant::System, container);
                        holding.fetch_add(1, Ordering::SeqCst);
                        while begun.load(Ordering::Acquire) <= round {
                            wait();
                        }
                        drop(held);
                    }
                });
            }
            // This thread only has to see that all hold: it gives its core away meanwhile.
            for round in 0..ROUNDS {
                while holding.load(Ordering::SeqCst) < HOLDERS * (round + 1) {
                    std::thread::yield_now();
                }
                begun.store(round + 1, Ordering::Release);
            }
        });
        let left = collab.inner.gates.lock().expect("gates").len();
        assert_eq!(
            left, 0,
            "of {ROUNDS} gates that {HOLDERS} holders let go together, {left} stayed in the map"
        );
    }

    #[test]
    #[should_panic(expected = "non-empty container_id")]
    fn empty_container_id_lock_key_is_rejected() {
        let collab = test_collab();
        let _ = collab.gate(Tenant::System, "");
    }
}
