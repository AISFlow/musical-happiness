//! Editing a card's body together: the one place that holds the Y document of each
//! body being edited, in a worker process ([`worker`]), and stores it.
//!
//! The websocket hands the commands and frames of each of its connections to the
//! connection's [`Seat`], and the rooms of the connections (`rooms`) call:
//!
//! - [`Collab::open`]: the whole document, opened from what is stored, or made from the
//!   card's body the first time (by the server, never by a client).
//! - [`Collab::take`]: takes an editor's update, logs it, and only then gives it back,
//!   with what a repair changed, to be sent to the other editors.
//! - [`Collab::state_vector`], [`Collab::diff`]: what an editor that comes back is
//!   missing.
//! - [`Collab::write_body`], [`Collab::close`]: writes the document's body to the
//!   card now; closes the document after that.
//! - [`Collab::subscribe`]: what happens to documents that editors have to know of
//!   ([`DocChange`]).
//!
//! An update is taken by the worker into a copy of the document, logged in
//! `body_updates`, and then given back: nothing is sent to anybody that the log does
//! not have. The body of the document is written to the card (`blocks.body`, which
//! everything else reads) two seconds after the last update, ten seconds after the
//! first one that is not written at the latest, and when the document is closed or the
//! server stops. Versions of the body are kept as `versions` says. The log is folded
//! into the stored state every [`FOLD_AFTER`] updates, once the body is written to its
//! card (the log says who typed what), and when the document closes; a
//! document whose state comes near its limit is made again from its body. A server that
//! ended before it wrote a body or folded a log does so when it starts again
//! ([`Collab::recover`]).

mod admission;
mod append;
mod caret;
#[cfg(unix)]
mod child;
mod frame;
mod lifecycle;
mod messages;
mod open;
mod operations;
mod place;
mod queue;
mod refusals;
mod removal;
mod rooms;
mod seat;
mod senders;
#[cfg(feature = "test-util")]
mod test_controls;
#[cfg(feature = "test-util")]
mod test_pauses;
mod upkeep;
mod versions;
mod whole;
pub mod worker;

pub use append::{Appender, CommentAnchor};
pub use queue::Outgoing;
pub(crate) use removal::Deletion;
#[cfg(feature = "test-util")]
pub use removal::DeletionStage;
pub(crate) use rooms::{AccessChange, AccessScope, Wall};
pub use seat::{Outbox, Seat};
pub use whole::{OverEditors, cards_written_whole, values_write_body_whole, writes_body_whole};

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fvoci_store::Tenant;
use tokio::sync::broadcast;

use crate::collab_worker::wire::{ASIDE_DOCUMENTS, Answer, Limits};
use crate::config::collab::CollabSettings;
use crate::error::AppError;
use crate::metrics::Metrics;
use place::Slot;
use worker::{Worker, WorkerCommand, WorkerSettings};

/// How many updates the log of a document holds before they are folded into its state.
pub const FOLD_AFTER: i64 = 200;

/// How long after a document could not be made again from its body it is tried again.
const REMAKE_RETRY: Duration = Duration::from_mins(1);

/// How long after the last update the body of a document is written to its card.
pub const WRITE_QUIET: Duration = Duration::from_secs(2);

/// How long after the first update that is not written the body is written at the
/// latest, whatever comes after it.
pub const WRITE_LONGEST: Duration = Duration::from_secs(10);

/// How many events a subscriber may fall behind before it misses some.
const EVENTS: usize = 256;

/// Runs the executable as the worker ([`crate::collab_worker`]) if its first argument
/// says it was started as one: `None` if it was not, else how the worker ended. The
/// executable does nothing else then: no configuration, runtime or log.
#[must_use]
pub fn run_as_worker() -> Option<anyhow::Result<()>> {
    crate::collab_worker::run_if_started_as_worker()
        .map(|ended| ended.map_err(|error| anyhow::anyhow!("the collab worker ended: {error}")))
}

/// The place of the documents of the bodies being edited. Cloning is cheap; every clone
/// is the same place.
#[derive(Debug, Clone)]
pub struct Collab {
    inner: Arc<Inner>,
}

type ContainerLocks = HashMap<(Tenant, String), Arc<tokio::sync::RwLock<()>>>;
type CardSlots = HashMap<String, (String, Arc<tokio::sync::Mutex<Slot>>)>;

#[derive(Debug)]
struct Inner {
    workers: Vec<Worker>,
    /// Per `(organization, container_id)`: a deletion excludes document work and changes
    /// to that container's card tree until it is done ([`removal`]).
    gates: Mutex<ContainerLocks>,
    /// Per `(organization, container_id)`: serializes `changing_structure` (read) with
    /// the `Deletion::Block` fast-path check (write) without blocking document work.
    structures: Mutex<ContainerLocks>,
    /// Home worker index assigned to each organization (`H-3`).
    tenant_slots: Mutex<HashMap<Tenant, usize>>,
    next_tenant_slot: AtomicUsize,
    /// How many documents each worker was given, of those that are open, but those
    /// opened aside.
    loads: Vec<AtomicUsize>,
    /// The share of documents opened aside, only to write their log to their card
    /// ([`Share::Aside`](crate::collab_worker::wire::Share::Aside)): of the whole server, so that a worker never holds more of
    /// them than it takes, whichever they are opened in. Who finds none free waits.
    aside: Arc<tokio::sync::Semaphore>,
    /// The documents that are open, or were and are closed for a while, by card: each
    /// entry stores `(container_id, slot)`.
    slots: Mutex<CardSlots>,
    /// The next number a document is opened under in a worker.
    numbers: AtomicU64,
    limits: Limits,
    /// How long after the first update no version of the body holds the next version
    /// is due (`collab_version_minutes`).
    version_interval: Duration,
    /// How much later than it is the versions take it to be: for the tests of what is
    /// kept as time passes.
    #[cfg(feature = "test-util")]
    version_time_passed: Mutex<Duration>,
    events: broadcast::Sender<DocEvent>,
    /// The connections that hold the documents together.
    rooms: rooms::Rooms,
    /// Who sent updates that ended a worker, and is held back for it.
    senders: senders::Senders,
    /// The cards whose next updates find the worker's process stopped for so many
    /// milliseconds ([`worker::Worker::stop_at`]), by their key in the place: for the
    /// tests of an update that ends its worker.
    #[cfg(feature = "test-util")]
    stalled_updates: Mutex<HashMap<String, u64>>,
    /// No body is written because it is due ([`Collab::leave_due_writes`]).
    #[cfg(feature = "test-util")]
    due_writes_left: std::sync::atomic::AtomicBool,
    /// What the next write of a body waits for, between reading its card and writing it:
    /// for the tests of what is written to the card meanwhile.
    #[cfg(feature = "test-util")]
    projection_pause: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
    /// Where the next deletion waits, for the tests of what happens meanwhile.
    #[cfg(feature = "test-util")]
    deletion_pause: Mutex<Option<removal::DeletionPause>>,
    /// What the next update waits for, between the worker taking it and the log
    /// having it: for the tests of what is sent on meanwhile.
    #[cfg(feature = "test-util")]
    log_pause: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
}

/// A document as an editor loads it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Loaded {
    /// The whole document, as a version 1 update.
    pub state: Vec<u8>,
    /// Which making of the document it is: what the editor sends with its updates and
    /// its state vectors. One more each time the document is made again.
    pub epoch: i64,
}

/// An update a document took.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Taken {
    /// Its number in the document's log.
    pub seq: i64,
    /// What a repair changed so that the document stays a body, as an update for every
    /// editor, the one that sent the update too; logged after it.
    pub repair: Option<Vec<u8>>,
    /// Whether the document was made again from its body after it (its state came near
    /// its limit): every editor loads it anew ([`DocChange::Remade`] says so as well),
    /// and the update and its repair, made against the document before, are not sent
    /// to anyone.
    pub remade: bool,
}

/// Something that happened to a document that the editors who hold it have to know.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocEvent {
    /// The organization of the card: the same identifier in another organization is
    /// another card.
    pub tenant: Tenant,
    /// The card whose document it is, in that organization.
    pub card_id: String,
    /// What happened.
    pub change: DocChange,
}

/// What happened to a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DocChange {
    /// It was made again from its body: an update made against the one before is
    /// refused (reason `update_out_of_step`). Editors load it anew.
    Remade,
    /// Its body was written whole over HTTP, and the document made again from it.
    /// Editors load it anew.
    Replaced,
    /// The worker that held it ended, or another process wrote what is stored of it
    /// (a server that took the lock of the server, or the one that lost it and has
    /// not noticed yet): it is opened again from what is stored. What an editor sent
    /// and was refused for that is not in it. Editors load it anew.
    Reopened,
    /// Its card's body was written whole while it was not open (its worker had ended
    /// over it), or it was closed after such a write because it could not be made
    /// again from that body: the next request opens it from the card. Editors load
    /// it anew.
    Closed,
}

impl Collab {
    /// The place, with workers started as `settings` say when they are first needed.
    ///
    /// # Errors
    ///
    /// Returns why the executable to start the workers from is not known.
    pub fn new(settings: &CollabSettings) -> anyhow::Result<Self> {
        Self::with_metrics(settings, &Metrics::none())
    }

    /// [`Collab::new`], with the workers counting their starts and their ends in
    /// `metrics`.
    ///
    /// # Errors
    ///
    /// As [`Collab::new`].
    pub fn with_metrics(settings: &CollabSettings, metrics: &Metrics) -> anyhow::Result<Self> {
        let command = match &settings.worker_command {
            Some(command) => command.clone(),
            None => WorkerCommand::this_executable()?,
        };
        let limits = Limits {
            update_bytes: settings.collab_update_bytes,
            state_bytes: settings.collab_state_bytes,
            body_bytes: u64::try_from(fvoci_model::BODY_MAX_BYTES).unwrap_or(u64::MAX),
            documents: u64::from(settings.collab_documents_per_worker),
            held_bytes: settings.held_bytes(),
        };
        let worker_settings = WorkerSettings {
            command,
            limits,
            timeout: Duration::from_millis(settings.collab_worker_timeout_ms),
            memory_bytes: settings.collab_worker_memory_bytes,
        };
        let count = usize::try_from(settings.collab_workers).unwrap_or(1).max(1);
        Ok(Self {
            inner: Arc::new(Inner {
                gates: Mutex::new(HashMap::new()),
                structures: Mutex::new(HashMap::new()),
                tenant_slots: Mutex::new(HashMap::new()),
                next_tenant_slot: AtomicUsize::new(0),
                workers: (0..count)
                    .map(|_| Worker::new(worker_settings.clone()).with_metrics(metrics.clone()))
                    .collect(),
                loads: (0..count).map(|_| AtomicUsize::new(0)).collect(),
                aside: Arc::new(tokio::sync::Semaphore::new(ASIDE_DOCUMENTS)),
                slots: Mutex::new(HashMap::new()),
                numbers: AtomicU64::new(1),
                limits,
                version_interval: settings.version_interval(),
                #[cfg(feature = "test-util")]
                version_time_passed: Mutex::new(Duration::ZERO),
                events: broadcast::channel(EVENTS).0,
                rooms: rooms::Rooms::new(settings),
                senders: senders::Senders::default(),
                #[cfg(feature = "test-util")]
                stalled_updates: Mutex::new(HashMap::new()),
                #[cfg(feature = "test-util")]
                due_writes_left: std::sync::atomic::AtomicBool::new(false),
                #[cfg(feature = "test-util")]
                projection_pause: Mutex::new(None),
                #[cfg(feature = "test-util")]
                deletion_pause: Mutex::new(None),
                #[cfg(feature = "test-util")]
                log_pause: Mutex::new(None),
            }),
        })
    }

    /// What happens to documents from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<DocEvent> {
        self.inner.events.subscribe()
    }
}

/// The bytes of an answer that carries them.
fn bytes(answer: Answer) -> Result<Vec<u8>, AppError> {
    match answer {
        Answer::Bytes(bytes) => Ok(bytes),
        other => Err(AppError::internal(format_args!(
            "the worker answered with no bytes: {other:?}"
        ))),
    }
}

/// Counts a document given to a worker.
fn given(load: &AtomicUsize) {
    load.fetch_add(1, Ordering::Relaxed);
}

/// Counts a document taken from a worker.
fn taken_from(load: &AtomicUsize) {
    let _ = load.try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
        count.checked_sub(1)
    });
}

/// Another organization's wall than [`Wall::for_tests`]: an organization is named here
/// rather than beside the walls, among the few places that name one for a handle.
#[cfg(test)]
pub(crate) fn another_wall_for_tests() -> Wall {
    Wall::of_tenant(Tenant::org("01930000-0000-7000-8000-0000000000aa").expect("an identifier"))
}
