//! Taking an update from a client.

mod applied;
mod in_place;

use thiserror::Error;
use yrs::{Doc, ReadTxn, StateVector, Transact, Update};

pub(crate) use applied::{
    Outcome, ReadFlags, Settled, check_applied, check_client_changes, check_total_changes,
    counted_sized, read, with_update_sized,
};
use applied::{deletions_in_order, origin_refusal};
#[cfg(any(test, feature = "test-util"))]
pub(crate) use applied::{placing_steps, with_update};
#[cfg(feature = "test-util")]
pub(crate) use in_place::{CaptureMode, TxnUpdateMode, apply_and_capture};
pub(crate) use in_place::{InPlaceDoc, UpdateInPlaceError, with_update_in_place};

use crate::placing::{self, Held, Sent};

/// Whether [`apply_and_check`](in_place::apply_and_check) captures an
/// [`ApplyDelta`](crate::block_cache::ApplyDelta) for incremental block-cache updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeltaMode {
    Skip,
    Capture,
}

/// The sizes an update may have and leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateLimits {
    /// The largest update, in bytes as it arrives.
    pub update_bytes: usize,
    /// The largest Y document an update may leave, in bytes as it is stored (a version
    /// 1 update of the whole document). The documents of this crate keep what was
    /// deleted (they are made without garbage collection), so a document grows with
    /// every edit even where the body does not.
    pub state_bytes: usize,
    /// The largest body an update may leave, in bytes of its stored JSON. Every body is
    /// held to [`fvoci_model::BODY_MAX_BYTES`] as well, so a larger value is that.
    pub body_bytes: usize,
    /// How many steps the Y library may have to take to place the changes of one
    /// update: changes of the document it walks past, and letters of changes it cuts,
    /// 256 a step ([`PLACING_STEPS`] for what a client sends); `None` for no count, for
    /// what was taken before and is read again. With a count, the deletions of each
    /// client must also come in order, without overlapping, as an editor writes them.
    pub placing_steps: Option<u64>,
    /// How many clients the document an update leaves may name ([`MAX_CLIENTS`] for
    /// what a client sends); `None` for no count, for what was taken before.
    pub clients: Option<usize>,
    /// How many changes one client may have in the document an update leaves, deleted
    /// ones too ([`MAX_CLIENT_CHANGES`] for what a client sends); `None` for no count,
    /// for what was taken before.
    pub client_changes: Option<u64>,
    /// How many changes the document an update leaves (or a stored state opened) may
    /// hold across all clients together, deleted ones too ([`MAX_TOTAL_CHANGES`]);
    /// `None` for no count.
    pub total_changes: Option<u64>,
    /// How many steps the Y library may take to read the document an update leaves
    /// from its state, as it does for every update after it and every time the
    /// document is opened ([`READING_STEPS`]); `None` for no count. The steps are
    /// counted from the state before the library reads it.
    pub reading_steps: Option<u64>,
}

/// How many clients a document an update a client sends leaves may name
/// ([`UpdateLimits::clients`]). The Y library reads the changes of a state client by
/// client and looks for each among the others, so that reading a state takes the
/// square of the clients it names: a letter typed into a document of 10,000 clients is
/// taken in 0.1 s, of 20,000 in 0.9 s and of 40,000 in 4.9 s (release build). An
/// editor takes a client for each time it opens the document, so a document grows to
/// it only in years; what holds one makes it again from its body, with one client,
/// well before.
pub const MAX_CLIENTS: usize = 16 * 1024;

/// How many changes one client may have in a document an update a client sends leaves,
/// deleted ones too ([`UpdateLimits::client_changes`]). The Y library keeps the changes
/// of a client in one array, and moves every later one of them each time it cuts one in
/// two: 17,500 cuts of one letter each, as many as an update of 64 KiB holds, took 3 s
/// where the client cut has 250,000 changes, 6.9 s at 520,000 and 26 s at 1,170,000
/// (release build, an idle machine), and 1.1 s where as many were spread over a hundred
/// clients. [`crate::from_body`] splits large marked bodies across contiguous descending
/// clients of at most `MAX_CLIENT_CHANGES / 4` (131,072) changes each so no client starts
/// near the three-quarters remake mark.
pub const MAX_CLIENT_CHANGES: u64 = 512 * 1024;

/// How many changes a document may hold across all clients together, deleted ones too
/// ([`UpdateLimits::total_changes`]). Bounds total CRDT block count against multi-client
/// fragmentation while staying above the worst-case allowlist-valid 100,000-node / 8 MiB
/// body (~660,372 changes) with over 120,000 changes of editing headroom.
pub const MAX_TOTAL_CHANGES: u64 = 768 * 1024;

/// How many steps the Y library may take to place the changes of one update a client
/// sends ([`UpdateLimits::placing_steps`]). A step past a change takes 50 to 110 ns
/// where the update is read once, and is taken again every time the library reads
/// the document again, where the change is of a client below the others of its list:
/// as the update is taken, as what it leaves is read again, and as it is repaired. An
/// update of 3 million steps of those, repaired, was taken in 1.9 to 2.0 s, and as many cuts
/// of a text of a million letters of three bytes in 0.3 s (release build, an idle
/// machine): within a fifth of the time a worker has for its answer. Steps that are
/// taken again at every reading are counted for the document as well
/// ([`READING_STEPS`]): an update of more of them than a document may have is refused
/// once it is applied, in under a second. An editor's update is a handful of steps. Past it are updates of a hundred changes that each go into a
/// list of tens of thousands, or of hundreds of cuts of a text of a million letters.
pub const PLACING_STEPS: u64 = 3 * 1024 * 1024;

/// How many steps the Y library may take to read a document from its state: the
/// document an update a client sends leaves, and one that was stored
/// ([`UpdateLimits::reading_steps`]). The library places a change by walking past the
/// changes between the neighbours it names, and walks so again every time it reads the
/// document from its state: once as what an update leaves is settled, again if a repair
/// changes the document, and once as a canonical document is opened. A step takes 0.13 to 0.24 µs in a
/// list of 50,000 (release build, a machine that does other work besides, at which
/// all the times here were measured; a busier one took twice as long), so each
/// reading of such a document at this many steps takes 0.15 to 0.25 s more than the
/// document's size asks: a paragraph typed
/// into a list of 50,000 at these steps was taken in 0.31 s where it took 0.06 s,
/// repaired in 0.74 s where it took 0.23 s, and the document was opened in 0.30 s
/// where it took 0.10 s. With the slowest update of the largest body (2.3 s, repaired)
/// that is within half the time a worker has for its answer (10 s). A step takes
/// longer the more changes a document has that lie far from their neighbours, 0.5 µs
/// in a list of 200,000 such and 0.7 to 0.9 µs in one of 700,000
/// (`tests/cost.rs`, `scattered`): such a document is slow by its size before its
/// steps are counted, 1.5 s a reading, which the limits of size and of a client's
/// changes are for, not this one.
///
/// What editors write is placed in a step or two where two people wrote at one place:
/// the largest bodies, edited, are under 5,000 steps (the changes of the body's
/// client, looked at once each while an edit waits for the one it names), and a
/// body's own document is none. Past it are documents with changes made to walk: 62
/// changes of 383 bytes that name the last of 50,000 children to their right and
/// nothing to their left are three million steps.
///
/// And past it are documents that thousands of sessions wrote one after the other,
/// with no change made for it. Each session is a client, whose changes wait for those
/// of the session it wrote after, and the library looks through all that wait each
/// time one does: 400 sessions of a paragraph are 289 steps, 400 of 50 changes
/// 15,000, and from a few thousand sessions on a session whose client is read before
/// the others brings the steps past the limit with its first paragraph, whatever
/// they were (4,000 sessions of 20 changes, 2,500 of 100: `tests/reading.rs`).
///
/// Before it comes to that, what holds a document goes by the steps the changes it
/// has may take once one more client is read first ([`crate::steps_ahead`]: each
/// change looked at once for each client), and makes the document again from its
/// body, which has no steps and one client: at an eighth of this ahead as the
/// document is closed with nobody holding it, and at three quarters under its
/// editors. What an update adds is not in that count (a change it writes, or cuts in
/// two, is a step for every 128 clients), so an update can still leave a document
/// past this limit: [`crate::take_update`] still takes it (repairing in place if
/// needed, without reading the slow state again) and marks [`crate::Taken::remake`] so
/// what holds it writes its body and makes it again from that without losing the
/// update.
///
/// A stored state past it is refused before the library reads it, in the time of the
/// count, which stops a little past the limit whatever the state holds: one that was
/// stored before the steps were counted, as every update taken since leaves a
/// document within it (or is made again from its body before its state is stored).
pub const READING_STEPS: u64 = 1024 * 1024;

/// Why an update is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum UpdateError {
    /// The update is larger than [`UpdateLimits::update_bytes`].
    #[error("the update is {size} bytes, more than the {limit} allowed")]
    TooLarge {
        /// The size of the update.
        size: usize,
        /// The limit it is past: [`UpdateLimits::update_bytes`].
        limit: usize,
    },
    /// The bytes are no update.
    #[error("the update cannot be read: {0}")]
    Unreadable(String),
    /// The update cannot be applied to the document.
    #[error("the update cannot be applied: {0}")]
    Unappliable(String),
    /// The deletions of a client in the update go back or overlap, which Yjs never
    /// writes: the library would walk the client's changes again for each.
    #[error("the deletions of client {client} go back to clock {start} from {end}")]
    DeletionsOutOfOrder {
        /// The Yjs client whose deletions they are, by its number.
        client: u64,
        /// Where the range that goes back starts.
        start: u32,
        /// Where the range before it ends.
        end: u32,
    },
    /// The update builds on changes the document does not have: a client's changes
    /// begin later than where the document has them, or part of the update waits for
    /// changes of another client instead of taking effect. A client sends what it has
    /// in order; one that leaves a gap is not in step with the document.
    #[error("the update builds on changes the document does not have")]
    MissingChanges,
    /// The update writes outside the fragment that holds the body.
    #[error("the update writes to the root {0:?}, which is not the body's")]
    UnexpectedRoot(String),
    /// The changes of the update would take the library more steps to place than
    /// [`UpdateLimits::placing_steps`]: each change that names a neighbour the document
    /// has to its left, or none, is counted what it may walk past, and each change it
    /// cuts its length.
    #[error(
        "the changes of the update would take {steps} steps to place in the document, \
         more than the {limit} allowed"
    )]
    PlacedPastTooMany {
        /// The steps its changes may take to place, counted no further than is needed
        /// to know that they are more than the limit.
        steps: u64,
        /// The limit it is past: [`UpdateLimits::placing_steps`].
        limit: u64,
    },
    /// With the update the document would name more clients than
    /// [`UpdateLimits::clients`].
    #[error(
        "with the update the document would name {clients} clients, more than the {limit} allowed"
    )]
    TooManyClients {
        /// The clients it would name.
        clients: usize,
        /// The limit it is past: [`UpdateLimits::clients`].
        limit: usize,
    },
    /// With the update a client of the document would have more changes than
    /// [`UpdateLimits::client_changes`].
    #[error(
        "with the update a client of the document would have {changes} changes, more than \
         the {limit} allowed"
    )]
    TooManyChanges {
        /// The most changes a client would have, deleted ones too.
        changes: u64,
        /// The limit it is past: [`UpdateLimits::client_changes`].
        limit: u64,
    },
    /// With the update the document would hold more changes across all clients than
    /// [`UpdateLimits::total_changes`].
    #[error(
        "with the update the document would have {changes} changes, more than the {limit} allowed"
    )]
    TooManyTotalChanges {
        /// The total changes across all clients, deleted ones too.
        changes: u64,
        /// The limit it is past: [`UpdateLimits::total_changes`].
        limit: u64,
    },
    /// With the update the library would take more steps to read the document from its
    /// state than [`UpdateLimits::reading_steps`].
    #[error(
        "with the update the document would take {steps} steps to read, more than the \
         {limit} allowed"
    )]
    TooManyReadingSteps {
        /// The steps it would take, counted no further than is needed to know that
        /// they are more than the limit.
        steps: u64,
        /// The limit it is past: [`UpdateLimits::reading_steps`].
        limit: u64,
    },
    /// With the update the document would be larger than [`UpdateLimits::state_bytes`].
    #[error("with the update the document would be {size} bytes, more than the {limit} allowed")]
    DocumentTooLarge {
        /// The size the document would have.
        size: usize,
        /// The limit it is past: [`UpdateLimits::state_bytes`].
        limit: usize,
    },
    /// With the update the document could not be read again from what is stored of it:
    /// the library took something that it writes in another form than it read it.
    #[error("with the update the document could not be read again: {0}")]
    LeavesUnreadable(String),
    /// The document the update was given for cannot be read again from its own state,
    /// so that no update can be taken for it. Nothing this crate takes leaves one so.
    #[error("the document cannot be read again from its own state: {0}")]
    DocumentUnreadable(String),
}

/// The whole of a Y document as a version 1 update: what is stored, and what brings an
/// empty document to the same state.
#[must_use]
pub fn state_of(doc: &Doc) -> Vec<u8> {
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// A copy of a Y document that shares nothing with it, which writes as `writer`, or as
/// a client new to it if `None`. (Cloning a `Doc` gives a second handle to the same
/// document.)
///
/// # Errors
///
/// Returns [`UpdateError::DocumentUnreadable`] if the document's own state cannot be
/// read again as any update is read.
#[cfg(any(test, feature = "test-util"))]
pub(crate) fn copy_of(doc: &Doc, writer: Option<u64>) -> Result<Doc, UpdateError> {
    crate::settle::doc_of_state(&state_of(doc), writer).map_err(UpdateError::DocumentUnreadable)
}

/// What the changes of an update are charged for the document of a state
/// ([`placing::charge`]): `copy` is the document as the library read it from `state`,
/// which holds `changes`, and `sent` the update as the library read it from `update`.
pub(crate) fn charged(
    copy: &Doc,
    (state, changes): (&[u8], u64),
    (update, sent): (&[u8], &Update),
    limit: u64,
) -> Result<u64, UpdateError> {
    let held = Held {
        state,
        changes,
        ends: &copy.transact().state_vector(),
    };
    let sent = Sent {
        update,
        covered: &sent.insertions(true),
        deleted: sent.delete_set(),
    };
    placing::charge(&held, &sent, limit)
        .map_err(|refusal| UpdateError::Unreadable(refusal.reason().to_owned()))
}

#[cfg(test)]
mod tests {
    use yrs::{Any, Number, Xml, XmlElementPrelim, XmlFragment};

    use super::*;
    use crate::FIELD;
    use crate::build::new_doc;
    use crate::settle::doc_of_state;

    const LIMITS: UpdateLimits = UpdateLimits {
        update_bytes: 1024,
        state_bytes: 1024,
        body_bytes: 1024,
        placing_steps: Some(PLACING_STEPS),
        clients: Some(MAX_CLIENTS),
        client_changes: Some(MAX_CLIENT_CHANGES),
        total_changes: Some(MAX_TOTAL_CHANGES),
        reading_steps: Some(READING_STEPS),
    };

    /// A document that holds what the library writes in a form the walk refuses: a
    /// whole number past 53 bits, put in here instead of by an update, as a part of the
    /// library that the walk does not know of could.
    fn unreadable() -> Doc {
        let doc = new_doc();
        let root = doc.get_or_insert_xml_fragment(FIELD);
        let mut txn = doc.transact_mut();
        let element = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        element.insert_attribute(&mut txn, "n", Any::Number(Number::Int((1 << 53) + 1)));
        drop(txn);
        doc
    }

    #[test]
    fn a_document_that_cannot_be_read_again_is_refused_and_does_not_panic() {
        let doc = unreadable();
        assert!(
            doc_of_state(&state_of(&doc), None).is_err(),
            "its state is not read"
        );
        assert!(
            matches!(copy_of(&doc, None), Err(UpdateError::DocumentUnreadable(_))),
            "no copy"
        );
        let empty = [0, 0];
        assert!(
            matches!(
                with_update(&doc, &empty, &LIMITS),
                Err(UpdateError::DocumentUnreadable(_))
            ),
            "no update is taken for it"
        );
    }

    #[test]
    fn a_state_is_read_again_only_whole() {
        let doc = new_doc();
        assert!(
            doc_of_state(&state_of(&doc), None).is_ok(),
            "the empty document"
        );
        // A change of client 5 that begins at clock 3: the changes before it are missing.
        let mut later = vec![1, 1, 5, 3, 4, 1, 7];
        later.extend_from_slice(b"default");
        later.extend_from_slice(&[1, b'a', 0]);
        assert!(doc_of_state(&later, None).is_err(), "a state with a hole");
    }
}
