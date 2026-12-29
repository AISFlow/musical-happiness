//! What the operations of a [`BodyDoc`] give back: the document with an update taken,
//! the document settled, a body made into one, and the counts of a state.

// Named by the documentation of what the calls give back, as it was beside them.
#[cfg(doc)]
use fvoci_model::Body;

use super::BodyDoc;
#[cfg(doc)]
use super::{state_counts, steps_ahead};
use crate::repair::{InPlaceRepair, Repair};
use crate::take::{TakeError, TakenCache};
use crate::update::UpdateError;

/// A document that an in-place update ([`BodyDoc::take_in_place`]) or cached state open
/// ([`BodyDoc::from_state`]) left, carrying a lightweight repair summary instead of a
/// materialized full [`Body`] JSON tree (call [`BodyDoc::body`] when the full JSON
/// document is needed, and [`BodyDoc::file_ids`] for referenced file IDs).
#[derive(Debug)]
#[non_exhaustive]
pub struct TakenInPlace {
    /// The updated or opened document, with its incremental caches up to date.
    pub doc: BodyDoc,
    /// What a repair changed to make it a body ([`InPlaceRepair`]).
    pub repair: InPlaceRepair,
    /// Its whole state ([`BodyDoc::state`]) when already encoded (always `Some` from
    /// [`BodyDoc::from_state`] and on fallback/settle passes; `None` when the incremental
    /// Pass 5–6 cache avoided re-encoding the full document).
    pub state: Option<Vec<u8>>,
    /// The exact size of its state ([`BodyDoc::state`]), in bytes.
    pub state_bytes: usize,
    /// How many changes it holds in total.
    pub changes: u64,
    /// The most changes one of its clients has, deleted ones too
    /// ([`crate::MAX_CLIENT_CHANGES`]).
    pub client_changes: u64,
    /// The steps the Y library takes to read it from its state
    /// ([`crate::READING_STEPS`]); 0 where the limits had no count of them.
    pub reading_steps: u64,
    /// The most steps the library may take to read it once one more client has
    /// written into it ([`steps_ahead`]); 0 where the limits had no count.
    pub steps_ahead: u64,
    /// Whether `doc` must be made again from its body ([`BodyDoc::from_body`]) before
    /// its state is stored or another update is taken ([`crate::Taken::remake`]).
    pub remake: bool,
    /// Whether the applied update or repair actually mutated the document.
    pub mutated: bool,
    /// Placing steps charged to this update (`0` when `limits.placing_steps` is `None`).
    pub placing_steps: u64,
}

/// A document that an update, or the reading of a stored state, left.
#[derive(Debug)]
#[non_exhaustive]
pub struct Changed {
    /// The new document.
    pub doc: BodyDoc,
    /// Its body, and what a repair changed to make it one ([`Repair`]).
    pub repair: Repair,
    /// Its whole state ([`BodyDoc::state`]), already encoded.
    pub state: Vec<u8>,
    /// The size of its state ([`BodyDoc::state`]), in bytes.
    pub state_bytes: usize,
    /// How many changes it holds in total.
    pub changes: u64,
    /// The most changes one of its clients has, deleted ones too
    /// ([`crate::MAX_CLIENT_CHANGES`]).
    pub client_changes: u64,
    /// The steps the Y library takes to read it from its state
    /// ([`crate::READING_STEPS`]); 0 where the limits had no count of them.
    pub reading_steps: u64,
    /// The most steps the library may take to read it once one more client has
    /// written into it ([`steps_ahead`]); 0 where the limits had no count.
    pub steps_ahead: u64,
    /// Whether `doc` must be made again from its body ([`BodyDoc::from_body`]) before
    /// its state is stored or another update is taken ([`crate::Taken::remake`]).
    pub remake: bool,
}

/// Why [`BodyDoc::take_in_place`] refused an update.
#[derive(Debug, thiserror::Error)]
pub enum BodyTakeError {
    /// Refused before the document was mutated; the untouched `doc` is returned.
    #[error("{error}")]
    Untouched {
        /// The unchanged document.
        doc: BodyDoc,
        /// Why the update was refused.
        #[source]
        error: TakeError,
    },
    /// Refused during or after mutating the document; the document was dropped and the
    /// caller must rebuild from its checkpoint with [`BodyDoc::rebuild`].
    #[error(transparent)]
    Dirty(#[from] TakeError),
}

/// A document verified to read back deterministically to the same state
/// ([`BodyDoc::settle`]), with its canonical state bytes and counts.
#[derive(Debug)]
#[non_exhaustive]
pub struct SettledDoc {
    /// The settled document.
    pub doc: BodyDoc,
    /// Its canonical whole state ([`BodyDoc::state`]), verified to round-trip via
    /// [`crate::same_state`].
    pub state: Vec<u8>,
    /// The size of `state`, in bytes.
    pub state_bytes: usize,
    /// How many changes it holds in total.
    pub changes: u64,
    /// The most changes one of its clients has, deleted ones too.
    pub client_changes: u64,
    /// The steps the Y library takes to read `state`.
    pub reading_steps: u64,
    /// The most steps the library may take once one more client has written into it.
    pub steps_ahead: u64,
}

/// Why [`BodyDoc::settle`] could not settle a document, returning the intact live
/// document so the caller can project its body and remake it without losing edits.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct SettleError {
    /// The intact live document whose body still holds every accepted edit.
    pub doc: BodyDoc,
    /// Why settling failed.
    #[source]
    pub error: UpdateError,
}

/// Counts read from a document's state in one pass ([`state_counts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateCounts {
    /// How many changes the state holds in total.
    pub changes: u64,
    /// The most changes one client has in the state, deleted ones too.
    pub client_changes: u64,
    /// The most steps the Y library may take to read it once one more client has
    /// written into it ([`steps_ahead`]).
    pub steps_ahead: u64,
}

/// A document freshly built from a stored body ([`BodyDoc::from_body_counted`]) together
/// with its canonical encoded state and counts, avoiding a separate encode and scan pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct MadeBody {
    /// The freshly built document, with its incremental caches prefilled.
    pub doc: BodyDoc,
    /// Its canonical whole state ([`BodyDoc::state`]).
    pub state: Vec<u8>,
    /// Its change and `steps_ahead` counts ([`state_counts`]).
    pub counts: StateCounts,
}

impl From<crate::Taken> for Changed {
    fn from(taken: crate::Taken) -> Self {
        Self {
            doc: BodyDoc {
                doc: taken.doc,
                cache: None,
            },
            repair: taken.repair,
            state: taken.state,
            state_bytes: taken.state_bytes,
            changes: taken.changes,
            client_changes: taken.client_changes,
            reading_steps: taken.reading_steps,
            steps_ahead: taken.steps_ahead,
            remake: taken.remake,
        }
    }
}

impl From<TakenCache> for TakenInPlace {
    fn from(taken: TakenCache) -> Self {
        Self {
            doc: BodyDoc {
                doc: taken.doc,
                cache: Some(taken.cache),
            },
            repair: taken.repair,
            state: taken.state,
            state_bytes: taken.state_bytes,
            changes: taken.changes,
            client_changes: taken.client_changes,
            reading_steps: taken.reading_steps,
            steps_ahead: taken.steps_ahead,
            remake: taken.remake,
            mutated: taken.mutated,
            placing_steps: taken.placing_steps,
        }
    }
}
