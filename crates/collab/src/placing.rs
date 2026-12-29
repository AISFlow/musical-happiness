//! How far the Y library may have to walk through a document to place the changes of
//! an update, counted before it is asked to.
//!
//! The library (yrs 0.28.1) places a change by the neighbours it names. Where the
//! change to its left is not followed by the change to its right, it walks on from
//! the left one: past every change that names the same left neighbour, and past every
//! change that names one it has walked past, until it meets the right one or a change
//! that is neither. Every change it walks past stands in the same list as the change
//! it places (the children of one node, the letters of one text, the values one
//! attribute had), so the walk is no longer than that list, with what was deleted
//! from it, which a document keeps. An editor's change is placed in a step or two; an
//! update made for it has each of its changes walk a whole list (5,400 changes of 59
//! kB walked the 50,000 children of one node for twelve seconds).
//!
//! So an update is charged, for each of its changes, the most the library may walk to
//! place it, and is refused where that is more than [`UpdateLimits::placing_steps`]
//! together:
//!
//! - A change that alone names a left neighbour of the same update, at the end of the
//!   change it names, is placed in one step: nothing else stands after that
//!   neighbour that the walk goes past. What is typed or pasted is one change placed
//!   in the document and the rest after it, each so.
//! - Every other change is charged the list it goes into: what the document holds of
//!   it before the update, the changes of the update that go into it, and the pieces
//!   the neighbours they name may cut its changes into.
//! - Or, if it is less, what stands below the left neighbour it names: the walk passes
//!   only changes that name that neighbour to their left, or one it passed already
//!   (yrs `Item::resolve_conflict`), so no more than the changes that name it, the
//!   changes that name those, and so on, and the pieces they are cut into. A change
//!   inserted where the document was made from a body, whose children name no left
//!   neighbour, is charged a few steps so. Nor what stands below the neighbour it
//!   names to its right, where that names the same place to its left and begins where
//!   it is named: the walk stops at it, and all of that comes after it. What is
//!   inserted between two paragraphs typed one after the other is charged a step so.
//!
//! A change that begins before where the document has its client's changes is cut
//! there by the library, and what is left is placed after the last of those it has,
//! whatever neighbour the change names (yrs `Item::integrate` with an offset): it is
//! charged so.
//!
//! Where a neighbour a change names, or an end of what an update deletes, falls inside
//! a change and not at its edge, the library cuts that change in two (yrs
//! `ItemContent::splice`): it counts letters from the start of the change to the cut,
//! a nanosecond each, and copies both halves. Each such cut is charged the length of
//! the change it falls in, a step for every [`PLACES_PER_STEP`] letters, and a run of
//! values [`VALUE_PLACES`] times as much: fourteen thousand deletions of a letter each,
//! from the end of a text of four million back to its start, took 25 seconds before
//! they were charged (deletions that go back are refused for their order now).
//!
//! The lists are read from the document's state, which names for each change its
//! neighbours and, where it names none, its parent: a change belongs to the list of
//! the neighbour it names. Reading them is a walk of the whole state, so it is left out
//! where every change that is charged a list, charged the whole document, and every
//! cut, charged as a run of values as long as the longest change of the document, are
//! within the limit already: an editor's update, which has a handful, unless the
//! document holds a change of more than about 800,000 letters.
//!
//! [`UpdateLimits::placing_steps`]: crate::UpdateLimits::placing_steps

mod clocks;
mod lists;

use std::collections::{HashMap, HashSet};

use yrs::{ClientID, ID, IdSet, StateVector};

use crate::scan::{Change, Id, Refusal};

use clocks::{Clocks, is_item};
use lists::Lists;

/// How many letters the library goes through cutting a change in the time of a step
/// of its walk. It counts them at 0.8 ns each, 1.4 ns for letters of three bytes, and
/// copies them at a twentieth of that; a step, walked again where the document is read
/// again, takes up to 600 ns.
pub(crate) const PLACES_PER_STEP: u64 = 256;

/// What a place of a run of values is charged as letters, cutting it: the library
/// copies every value of the run, at 30 ns each, and keeps 47 bytes of it for each cut
/// until the update is taken (yrs 0.28.1). So many cuts of a run of 20,000 values took
/// 190 MB.
pub(crate) const VALUE_PLACES: u64 = 2 * PLACES_PER_STEP;

/// A document as its state, with what the library read of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held<'bytes> {
    /// The state, which the walk has taken ([`scan::check`](crate::scan::check)).
    pub(crate) state: &'bytes [u8],
    /// How many changes the walk found in it ([`scan::Walked::changes`](crate::scan::Walked::changes)).
    pub(crate) changes: u64,
    /// How far the library read each client's changes in it.
    pub(crate) ends: &'bytes StateVector,
}

/// An update, with what the library read of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sent<'bytes> {
    /// The update, which the walk has taken.
    pub(crate) update: &'bytes [u8],
    /// The places the library read its changes to cover.
    pub(crate) covered: &'bytes IdSet,
    /// The places it deletes.
    pub(crate) deleted: &'bytes IdSet,
}

/// What the changes of an update are charged for a document: no less than the changes
/// the library walks past to place them. An update charged more than `limit` is
/// charged no more exactly than that it is past it.
///
/// # Errors
///
/// Returns [`Refusal::Lengths`] if the update, or the state, is not read here as long
/// as the library read it: the neighbours a change names would be found in another
/// place here than there.
pub(crate) fn charge(held: &Held<'_>, sent: &Sent<'_>, limit: u64) -> Result<u64, Refusal> {
    charge_with_state(held.changes, held.ends, None, || held.state, sent, limit)
}

/// As [`charge`], using `cut_inside_cached` (when `Some`) to compute cut costs in
/// `O(|cuts| log N)` without encoding or scanning `state`, and computing the document's
/// encoded state lazily via `state_bytes` only if `Lists::of` or uncached cut lookup is
/// needed.
pub(crate) fn charge_lazy<'a>(
    changes: u64,
    ends: &StateVector,
    cut_inside_cached: Option<&dyn Fn(Id) -> Option<u64>>,
    state_bytes: impl FnOnce() -> &'a [u8],
    sent: &Sent<'_>,
    limit: u64,
) -> Result<u64, Refusal> {
    charge_with_state(changes, ends, cut_inside_cached, state_bytes, sent, limit)
}

fn charge_with_state<'a>(
    changes: u64,
    ends: &StateVector,
    cut_inside_cached: Option<&dyn Fn(Id) -> Option<u64>>,
    state_bytes: impl FnOnce() -> &'a [u8],
    sent: &Sent<'_>,
    limit: u64,
) -> Result<u64, Refusal> {
    let update = Placed::read(sent, ends)?;
    let cuts = cuts(&update, sent.deleted);
    // No change of the document is longer than the most it has of a client.
    let longest = ends
        .iter()
        .map(|(_, clock)| u64::from(*clock))
        .chain(update.clocks.ends.iter().copied())
        .max()
        .unwrap_or(0);
    let walks = update.at_most(changes);
    let at_most = walks.saturating_add(steps_of(
        count(cuts.len())
            .saturating_mul(longest)
            .saturating_mul(VALUE_PLACES),
    ));
    if at_most <= limit {
        return Ok(at_most);
    }
    if let Some(cut_fn) = cut_inside_cached {
        let cutting = steps_of(
            cuts.iter()
                .map(|cut| {
                    let known = u64::from(ends.get(&ClientID::new(cut.0)));
                    if cut.1 < known {
                        cut_fn(*cut)
                    } else {
                        update.new_item_of(*cut).and(update.clocks.cut_inside(*cut))
                    }
                    .unwrap_or(0)
                })
                .fold(0, u64::saturating_add),
        );
        if walks.saturating_add(cutting) <= limit {
            return Ok(walks.saturating_add(cutting));
        }
    }
    let state = state_bytes();
    let clocks = Clocks::read(
        state,
        |_, _| {},
        |run| u64::from(ends.get(&ClientID::new(run.client))) == run.end,
    )?;
    let cutting = steps_of(
        cuts.iter()
            .map(|cut| update.cut_inside(&clocks, *cut))
            .fold(0, u64::saturating_add),
    );
    if walks.saturating_add(cutting) <= limit {
        return Ok(walks.saturating_add(cutting));
    }
    Ok(Lists::of(state, &clocks, &update)?
        .charge()
        .saturating_add(cutting))
}

fn count(number: usize) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

/// The steps the cutting of so many letters is charged ([`PLACES_PER_STEP`]).
fn steps_of(places: u64) -> u64 {
    places.div_ceil(PLACES_PER_STEP)
}

/// Where the library may cut a change in two for an update, as the place a cut goes
/// before: after the neighbour each change that comes names to its left, before the
/// one it names to its right, and at both ends of every stretch the update deletes.
fn cuts(update: &Placed<'_>, deleted: &IdSet) -> HashSet<Id> {
    let mut cuts = HashSet::new();
    for (change, standing) in update.changes.iter().zip(&update.standings) {
        if *standing != Standing::Left {
            cuts.extend(
                change
                    .left
                    .map(|(client, clock)| (client, clock.saturating_add(1))),
            );
            cuts.extend(change.right);
        }
    }
    for (client, ranges) in deleted.iter() {
        for range in ranges.iter() {
            let client = client.get();
            cuts.insert((client, u64::from(range.start)));
            cuts.insert((client, u64::from(range.end)));
        }
    }
    cuts
}

/// How the library places a change of an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Not at all: a stretch that was collected, or what the document has already.
    Left,
    /// In one step, after a change of the same update that nothing else follows.
    Follows,
    /// By a walk through its list.
    Walks,
}

/// The changes of an update, with how the library places each.
#[derive(Debug)]
struct Placed<'bytes> {
    clocks: Clocks,
    changes: Vec<Change<'bytes>>,
    /// The client of each change.
    clients: Vec<u64>,
    standings: Vec<Standing>,
    /// How far the document has each client's changes: what an update says again
    /// from before there, the library leaves out.
    known: &'bytes StateVector,
}

impl<'bytes> Placed<'bytes> {
    fn read(sent: &Sent<'bytes>, known: &'bytes StateVector) -> Result<Self, Refusal> {
        let covered = |client: u64, clock: u64| {
            u32::try_from(clock).is_ok_and(|clock| {
                sent.covered
                    .contains(&ID::new(ClientID::new(client), clock))
            })
        };
        let mut changes = Vec::new();
        let mut clients = Vec::new();
        let clocks = Clocks::read(
            sent.update,
            |(client, _), change| {
                changes.push(*change);
                clients.push(client);
            },
            |run| {
                !covered(run.client, run.end)
                    && (run.end == run.begin || covered(run.client, run.end - 1))
            },
        )?;
        let mut placed = Self {
            clocks,
            changes,
            clients,
            standings: Vec::new(),
            known,
        };
        placed.trim();
        placed.standings = placed.standings();
        Ok(placed)
    }

    /// Names, for each change that begins before where the document has its client's
    /// changes and ends past it, the neighbour the library places what is left of it
    /// after: the last of those changes the document has.
    fn trim(&mut self) {
        for at in 0..self.changes.len() {
            let client = self.clients[at];
            let known = self.known(client);
            if self.clocks.items[at] && self.clocks.begins[at] < known && known < self.end_of(at) {
                self.changes[at].left = Some((client, known - 1));
            }
        }
    }

    fn known(&self, client: u64) -> u64 {
        u64::from(self.known.get(&ClientID::new(client)))
    }

    /// The change of this update that covers a place the document has not, by its
    /// number.
    fn new_item_of(&self, id: Id) -> Option<usize> {
        let at = self.clocks.block_of(id)?;
        (self.clocks.items[at] && id.1 >= self.known(id.0)).then_some(at)
    }

    /// The clock after the last place of a change.
    fn end_of(&self, at: usize) -> u64 {
        self.clocks.begins[at].saturating_add(self.changes[at].content.length())
    }

    /// What a cut before the place of an identifier is charged ([`Clocks::cut_inside`]):
    /// in a change of the document, or else in one of this update that comes.
    fn cut_inside(&self, held: &Clocks, cut: Id) -> u64 {
        match held.block_of(cut) {
            Some(_) => held.cut_inside(cut),
            None => self.new_item_of(cut).and(self.clocks.cut_inside(cut)),
        }
        .unwrap_or(0)
    }

    fn standings(&self) -> Vec<Standing> {
        let comes = |at: usize| {
            let known = self.known(self.clients[at]);
            self.clocks.items[at] && !(self.clocks.begins[at] < known && self.end_of(at) <= known)
        };
        // How many changes that come name each place of the update to their left.
        let mut followers: HashMap<Id, u32> = HashMap::new();
        for (at, change) in self.changes.iter().enumerate() {
            if let Some(left) = change.left.filter(|_| comes(at)) {
                *followers.entry(left).or_insert(0) += 1;
            }
        }
        (0..self.changes.len())
            .map(|at| {
                if !comes(at) {
                    return Standing::Left;
                }
                let alone_after_a_whole_change = self.changes[at].left.is_some_and(|left| {
                    followers.get(&left) == Some(&1)
                        && self
                            .new_item_of(left)
                            .is_some_and(|named| self.end_of(named) == left.1 + 1)
                });
                if alone_after_a_whole_change {
                    Standing::Follows
                } else {
                    Standing::Walks
                }
            })
            .collect()
    }

    fn standing(&self, standing: Standing) -> u64 {
        count(
            self.standings
                .iter()
                .filter(|other| **other == standing)
                .count(),
        )
    }

    /// What the update is charged at most, whatever lists its changes go into: each
    /// that walks, the whole document and three times the update (its changes, and
    /// the two pieces more each may cut a change into).
    fn at_most(&self, held_changes: u64) -> u64 {
        let walks = self.standing(Standing::Walks);
        let follows = self.standing(Standing::Follows);
        let coming = walks.saturating_add(follows);
        let list = held_changes.saturating_add(coming.saturating_mul(3));
        walks.saturating_mul(list).saturating_add(follows)
    }
}
