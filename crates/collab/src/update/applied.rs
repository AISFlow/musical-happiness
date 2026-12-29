//! An update as it is read and applied to a copy of a document, and the document that
//! comes back: counted, sized, and charged for its changes.

use std::collections::HashSet;

use yrs::updates::decoder::Decode;
use yrs::{ClientID, Doc, ID, Out, ReadTxn, Transact, Update};

use super::in_place::{ApplyTarget, apply_and_check};
use super::{DeltaMode, UpdateError, UpdateLimits, charged, state_of};
use crate::FIELD;
use crate::block_cache::ApplyDelta;
use crate::reading::{self, ReadingCache};
use crate::scan::{self, Content, Id, Refusal};
use crate::settle::{check_ends, read_state, settled_from};

/// Risky patterns and newly inserted shared-type IDs spotted while scanning an incoming
/// update against the document's state vector.
#[derive(Debug, Default)]
pub(crate) struct ReadFlags {
    /// At least one non-GC item starts before the document's known clock for its client
    /// and extends past it, so `yrs`'s `BlockSet::exclude` trims it in place.
    pub(crate) partial_overlap: bool,
    /// Either `partial_overlap` is true or the update has two consecutive items of the
    /// same client sharing a `right_origin` that could squash in `commit()`, requiring a
    /// pre-apply linear origin check before handing the update to `yrs`.
    pub(crate) check_origins_before_apply: bool,
    /// Shared-type (`Content::Type`) IDs newly introduced without an explicit wire
    /// `member` (`begin >= floor`, `member == None`).
    pub(crate) new_types: Vec<ID>,
}

/// Reads the bytes of an update for a document, after the walk that keeps from the
/// library what it does not survive (`scan`), with how many clients the document names
/// with it and any risky patterns that need pre-apply origin checks.
pub(crate) fn read(doc: &Doc, update: &[u8]) -> Result<(Update, usize, ReadFlags), UpdateError> {
    // A client's changes go on from where the document has them: the library would
    // take changes that begin later and leave a hole before them.
    let known = doc.transact().state_vector();
    let mut flags = ReadFlags::default();
    let mut invalid_origin = false;
    let mut has_both_origins = false;
    let mut has_squash_pair = false;
    let mut multi_unit_clients: HashSet<u64> = HashSet::new();
    let mut referenced_clients: HashSet<u64> = HashSet::new();
    let mut prev_in_client: Option<(u64, u64, Option<Id>)> = None;
    let walked = scan::walk(update, |(client, begin), change| {
        if change.left.is_some() && change.left == change.right {
            invalid_origin = true;
        }
        let len = change.content.length();
        if len == 0 {
            // `yrs::Update::decode` drops zero-length items without advancing the clock,
            // so keep `prev_in_client` intact across them.
            return;
        }
        if matches!(change.content, Content::Collected(_)) {
            prev_in_client = None;
            return;
        }
        let end = begin.saturating_add(len);
        let floor = u64::from(known.get(&ClientID::new(client)));
        if end > floor {
            if matches!(change.content, Content::Type)
                && change.member.is_none()
                && let Ok(clock) = u32::try_from(begin)
            {
                flags.new_types.push(ID::new(ClientID::new(client), clock));
            }
            if scan::names_self(client, begin.max(floor), end, change) {
                invalid_origin = true;
            }
            if change.left.is_some() && change.right.is_some() {
                has_both_origins = true;
            }
            if end - begin.max(floor) >= 2 {
                multi_unit_clients.insert(client);
            }
            if let Some((other, _)) = change.left {
                referenced_clients.insert(other);
            }
            if let Some((other, _)) = change.right {
                referenced_clients.insert(other);
            }
        }
        if begin < floor && end > floor {
            flags.partial_overlap = true;
            flags.check_origins_before_apply = true;
        }
        if let Some((prev_client, prev_end, prev_right)) = prev_in_client
            && prev_client == client
            && begin == prev_end
            && change.left == Some((client, prev_end - 1))
            && change.right == prev_right
        {
            has_squash_pair = true;
        }
        prev_in_client = Some((client, end, change.right));
    })
    .map_err(|refusal| UpdateError::Unreadable(refusal.reason().to_owned()))?;
    if invalid_origin {
        return Err(UpdateError::Unreadable(Refusal::Origin.reason().to_owned()));
    }
    let mut clients = known.len();
    for (client, clock) in walked.begins {
        let client = ClientID::new(client);
        if clock > u64::from(known.get(&client)) {
            return Err(UpdateError::MissingChanges);
        }
        if !known.contains_client(&client) {
            clients += 1;
        }
    }
    let update =
        Update::decode_v1(update).map_err(|error| UpdateError::Unreadable(error.to_string()))?;
    if has_both_origins
        && (has_squash_pair
            || multi_unit_clients.iter().any(|client| {
                referenced_clients.contains(client)
                    || update.delete_set().get(&ClientID::new(*client)).is_some()
            }))
    {
        flags.check_origins_before_apply = true;
    }
    Ok((update, clients, flags))
}

/// Checks post-apply invariants on `doc`: no waiting changes and no unexpected roots.
pub(crate) fn check_applied(doc: &Doc) -> Result<(), UpdateError> {
    let txn = doc.transact();
    if txn.has_missing_updates() {
        return Err(UpdateError::MissingChanges);
    }
    for (name, root) in txn.root_refs() {
        if name != FIELD || !matches!(root, Out::YXmlFragment(_)) {
            return Err(UpdateError::UnexpectedRoot(name.to_owned()));
        }
    }
    Ok(())
}

/// Maps a pre-apply [`Refusal`] from [`reading::check_update_origins`] to an
/// [`UpdateError`], preserving [`UpdateError::MissingChanges`] for out-of-step updates.
pub(super) fn origin_refusal(refusal: Refusal) -> UpdateError {
    match refusal {
        Refusal::Gap => UpdateError::MissingChanges,
        other => UpdateError::Unreadable(other.reason().to_owned()),
    }
}

/// Encodes `doc`'s state, checks `state_bytes`, enforces strict origin placement, counts
/// reading steps and client changes, and verifies client end clocks — without dropping
/// and re-decoding `doc` (settle re-read runs at open, fold, and close instead).
///
/// When `limits.reading_steps` is `None` (so conflict-list reachability is not walked) or
/// when `reading::count_strict` detects non-YATA origins, falls back to [`settled_from`]
/// so non-deterministic states are still caught.
pub(crate) fn counted_sized(doc: Doc, limits: &UpdateLimits) -> Result<Settled, UpdateError> {
    let state = state_of(&doc);
    let state_bytes = state.len();
    if state_bytes > limits.state_bytes {
        return Err(UpdateError::DocumentTooLarge {
            size: state_bytes,
            limit: limits.state_bytes,
        });
    }
    let unreadable = |refusal: Refusal| UpdateError::LeavesUnreadable(refusal.reason().to_owned());
    let Some(limit) = limits.reading_steps else {
        // Without reading-step counting, `Replay::resolve` does not walk conflict lists
        // to detect unreachable `right_origin`s; settle directly to preserve invariants.
        let mut settled = settled_from(doc, state, limits)?;
        settled.needs_settle = true;
        return Ok(settled);
    };
    let (read, reading_cache) =
        reading::count_strict_with_cache(&state, limit).map_err(unreadable)?;
    check_client_changes(read.walked.most, limits)?;
    check_total_changes(read.walked.changes, limits)?;
    check_ends(&doc, &read.ends).map_err(unreadable)?;
    if read.steps > limit {
        return Ok(Settled {
            doc,
            state: Some(state),
            state_bytes,
            changes: read.walked.changes,
            client_changes: read.walked.most,
            reading_steps: read.steps,
            steps_ahead: read.ahead,
            outcome: Outcome::Remake {
                steps: read.steps,
                limit,
            },
            needs_settle: read.needs_settle,
            doc_rebuilt: false,
            delta: None,
            mutated: true,
            placing_steps: 0,
            reading_cache: None,
        });
    }
    if read.needs_settle {
        let mut settled = settled_from(doc, state, limits)?;
        settled.needs_settle = true;
        return Ok(settled);
    }
    Ok(Settled {
        doc,
        state: Some(state),
        state_bytes,
        changes: read.walked.changes,
        client_changes: read.walked.most,
        reading_steps: read.steps,
        steps_ahead: read.ahead,
        outcome: Outcome::Settled,
        needs_settle: false,
        doc_rebuilt: false,
        delta: None,
        mutated: true,
        placing_steps: 0,
        reading_cache,
    })
}

/// The Y document as it would be with a client's update: a copy of `doc` with the
/// update applied and strictly checked. `doc` itself is not changed.
///
/// What comes back has still to be projected and, where that fails, repaired: this only
/// refuses what cannot be taken at all. [`crate::take_update`] does all of it, and says
/// what a server that calls it keeps in mind about time.
///
/// Not everything an update may write is read by the projection: attributes the schema
/// does not have, attributes of a text. No editor reads them
/// either. They stay in the document, and [`UpdateLimits::state_bytes`] is what bounds
/// them.
///
/// # Errors
///
/// Returns an [`UpdateError`] if the update is too large, is no update, cannot be
/// applied, leaves a part of itself waiting for changes the document does not have,
/// writes to another root than the body's, leaves the document too large or with
/// misplaced origins, or if `doc` itself cannot be read again.
#[cfg(any(test, feature = "test-util"))]
pub(crate) fn with_update(
    doc: &Doc,
    update: &[u8],
    limits: &UpdateLimits,
) -> Result<Doc, UpdateError> {
    with_update_sized(doc, update, limits).map(|settled| settled.doc)
}

/// [`with_update`], with the encoded state and counts of what comes back.
pub(crate) fn with_update_sized(
    doc: &Doc,
    update: &[u8],
    limits: &UpdateLimits,
) -> Result<Settled, UpdateError> {
    if update.len() > limits.update_bytes {
        return Err(UpdateError::TooLarge {
            size: update.len(),
            limit: limits.update_bytes,
        });
    }
    let (sent, clients, flags) = read(doc, update)?;
    // Before the document is read, which takes the square of its clients.
    if let Some(limit) = limits.clients
        && clients > limit
    {
        return Err(UpdateError::TooManyClients { clients, limit });
    }
    let state = state_of(doc);
    let (copy, walked) = read_state(&state).map_err(UpdateError::DocumentUnreadable)?;
    let mut placing_steps = 0_u64;
    if let Some(limit) = limits.placing_steps {
        deletions_in_order(&sent)?;
        let steps = charged(&copy, (&state, walked.changes), (update, &sent), limit)?;
        if steps > limit {
            return Err(UpdateError::PlacedPastTooMany { steps, limit });
        }
        placing_steps = steps;
    }
    if flags.check_origins_before_apply {
        let known = copy.transact().state_vector();
        reading::check_update_origins(&state, &known, update).map_err(origin_refusal)?;
    }
    let result = apply_and_check(
        ApplyTarget {
            doc: copy,
            reading_cache: None,
            prior_state: Some(&state),
            placing_steps,
        },
        sent,
        flags,
        limits,
        DeltaMode::Skip,
    );
    drop(state);
    result
}

/// Refuses an update whose deletions of a client go back or overlap. The library walks
/// the blocks of a client from the start of each range to its end, deleted or not, in
/// the order the ranges are written: one range written 16,000 times over a client of
/// 75,000 blocks took 7 to 13 s. Yjs writes the ranges of a client in order and merged,
/// so an editor's update always passes.
pub(super) fn deletions_in_order(update: &Update) -> Result<(), UpdateError> {
    for (client, ranges) in update.delete_set().iter() {
        let mut end = 0;
        for range in ranges.iter() {
            if range.start < end {
                return Err(UpdateError::DeletionsOutOfOrder {
                    client: client.get(),
                    start: range.start,
                    end,
                });
            }
            end = range.end;
        }
    }
    Ok(())
}

/// What the changes of `update` are charged for `doc`, counted list by list whatever
/// the update holds.
#[cfg(any(test, feature = "test-util"))]
pub(crate) fn placing_steps(doc: &Doc, update: &[u8]) -> Result<u64, UpdateError> {
    let (sent, _, _) = read(doc, update)?;
    let state = state_of(doc);
    let (copy, walked) = read_state(&state).map_err(UpdateError::DocumentUnreadable)?;
    // Past a limit of nothing every update is counted list by list.
    charged(&copy, (&state, walked.changes), (update, &sent), 0)
}

/// Whether validating or settling a state stayed within [`UpdateLimits::reading_steps`]
/// or stopped because reading its state would take more steps than allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Within [`UpdateLimits::reading_steps`] (or uncounted).
    Settled,
    /// Reading its state would take `steps` steps, past `limit`. Must be made again
    /// from its body before its state is stored or another update is taken.
    Remake { steps: u64, limit: u64 },
}

/// A document with its encoded state bytes, total change count, the most changes of one
/// of its clients, the steps the library takes to read it from its state, and the most
/// it may take once one more client has written into it (0 where they are not counted).
#[derive(Debug)]
pub(crate) struct Settled {
    pub(crate) doc: Doc,
    pub(crate) state: Option<Vec<u8>>,
    pub(crate) state_bytes: usize,
    pub(crate) changes: u64,
    pub(crate) client_changes: u64,
    pub(crate) reading_steps: u64,
    pub(crate) steps_ahead: u64,
    pub(crate) outcome: Outcome,
    pub(crate) needs_settle: bool,
    /// True when `doc` was replaced by a freshly decoded `Doc` during settling (so any
    /// prior in-place `BlockCache` must be rebuilt from scratch).
    pub(crate) doc_rebuilt: bool,
    /// Captured in-place mutation delta when `DeltaMode::Capture` was requested and `doc`
    /// stayed in place (`!doc_rebuilt`).
    pub(crate) delta: Option<ApplyDelta>,
    /// Whether the applied update actually mutated the document.
    pub(crate) mutated: bool,
    /// Placing steps charged to this update (`0` when `limits.placing_steps` is `None`).
    pub(crate) placing_steps: u64,
    /// Synchronized Pass 5–6 [`ReadingCache`] when the state is conflict-free and cacheable.
    pub(crate) reading_cache: Option<Box<ReadingCache>>,
}

/// Refuses a state whose client with the most changes is past
/// [`UpdateLimits::client_changes`].
pub(crate) fn check_client_changes(changes: u64, limits: &UpdateLimits) -> Result<(), UpdateError> {
    if let Some(limit) = limits.client_changes
        && changes > limit
    {
        return Err(UpdateError::TooManyChanges { changes, limit });
    }
    Ok(())
}

/// Refuses a state whose total changes across all clients are past
/// [`UpdateLimits::total_changes`].
pub(crate) fn check_total_changes(changes: u64, limits: &UpdateLimits) -> Result<(), UpdateError> {
    if let Some(limit) = limits.total_changes
        && changes > limit
    {
        return Err(UpdateError::TooManyTotalChanges { changes, limit });
    }
    Ok(())
}
