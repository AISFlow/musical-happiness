//! How many steps the Y library takes to read a document from its state, counted from
//! the bytes before it is asked to.
//!
//! The library (yrs 0.28.2) reads a state change by change, and places each among the
//! others of its list by the neighbours it names. Where the change to its left is not
//! followed by the change to its right, it walks on from the left one past every
//! change that names the same left neighbour, or one it walked past, until it meets
//! the right one or a change that is neither (`Item::resolve_conflict`). What an editor
//! writes is placed without a walk, or in a step or two where two people wrote at one
//! place. An update made for it names the last child of a long list to its right and
//! nothing to its left, with a client above the list's: each such change walks the
//! whole list, and walks it again every time the document is read, as an update is
//! taken and as the document is opened. An update is charged what its changes may walk
//! once ([`crate::placing`]); what they cost every later reading is counted here, for
//! the document: 62 changes of 383 bytes added 0.8 s to every reading of a document of
//! 50,000 paragraphs, and a dozen such updates made a document no worker opened in
//! its time.
//!
//! So the reading is done here first, on what the walk ([`crate::scan`]) reads of the
//! bytes, as the library does it:
//!
//! - It takes the clients from the highest down, and each client's changes in their
//!   order. A change that names one the document does not have yet waits on a stack
//!   while the other client's next change is taken (`BlockPicker`); the library looks
//!   through the stack each time, which is counted.
//! - It finds the neighbours a change names, cutting the change one lies inside. The
//!   changes are cut here beforehand, at every place a change names: a walk goes past
//!   two pieces where the library goes past one change, and takes them as it takes the
//!   one. Each cut is charged what the library pays for it: the changes of that client
//!   it moves, and the letters it copies.
//! - It takes the parent of a change from its neighbours, and puts the change in no
//!   list where it has none.
//! - It walks as above, keeping the changes it walked past in two sets, one of which
//!   it empties whenever the change moves right: emptying is charged the most the set
//!   held, as the table it clears is that large.
//!
//! The count is of the walk here, so it is the library's or more: a change of the
//! library that this cuts in two is two steps. It is the same every time, whatever the
//! machine does besides. Counting stops a little past the count it is asked for, so
//! that a state made to be counted for long is not.
//!
//! Measured (`tests/cost.rs`, `reading`, release build), the library takes 0.13 to
//! 0.24 µs for a step counted here where the steps are of its walk in a list of 50,000,
//! and less where they are of what is charged beside it. A step takes longer the more
//! changes the document has that lie far from their neighbours, as the walk goes
//! from one to the next wherever it is: 0.5 µs in a list of 200,000 such, 0.7 to 0.9 µs
//! in one of 700,000 (`scattered`). That is the document's size, which the count does
//! not weigh: a document of that many changes is slow to read with no steps at all.
//! The lists the reading here leaves are held to the library's own, state by state
//! (`tests/reading.rs`). What editors write into the largest bodies is a few thousand
//! steps at the most, of the changes that wait for another client's
//! (`tests/honest.rs`), and a body's own document is none; a document of thousands of
//! sessions that each wrote after the one before is as many steps as one made to be
//! walked, and as slow ([`crate::READING_STEPS`]).

mod cache;
#[cfg(any(test, feature = "test-util"))]
mod inspect;
mod integrate;
mod origins;
mod replay;

use std::collections::HashMap;

use crate::scan::{Id, Refusal, Walked};

pub(crate) use cache::{
    DirectItem, FastApply, ReadingCache, ReadingCacheBuilder, count_strict_with_cache,
};
#[cfg(any(test, feature = "test-util"))]
pub use inspect::List;
#[cfg(any(test, feature = "test-util"))]
pub(crate) use inspect::{lists, looked};
pub(crate) use origins::check_update_origins;

/// How many entries of the stack of waiting changes the library looks through in the
/// time of a step of its walk: it compares the client of each, at 1.4 ns (8,000 clients
/// that each waited for the one below, the lowest for the last of 100,000 changes, were
/// read in 1.1 s), so these take 0.18 µs. With it the clients a document may name
/// ([`crate::MAX_CLIENTS`]), each waiting for the one below, are the steps a document
/// may take to read ([`crate::READING_STEPS`]): the two limits are of the same time.
pub(crate) const LOOKED_PER_STEP: u64 = 128;

/// How many changes of a client the library moves, cutting one of them, in the time of
/// a step of its walk: it moves every later one in the client's array, at 0.5 ns each
/// (8,000 cuts of the first of a client's 400,000 changes took 1.6 s).
const MOVED_PER_STEP: u64 = 128;

/// How many changes the set the library empties may have held for the emptying to
/// take the time of a step of its walk: it clears a table of a byte or two for each
/// (a walk that kept 25,000 changes and then emptied the set at each of 25,000 more
/// took half as long again as one that emptied nothing).
const EMPTIED_PER_STEP: u64 = 4096;

/// No piece, where a piece is named by its number.
const NONE: u32 = u32::MAX;

/// No identifier, where one is packed ([`Replay::pack`]).
const NO_ID: u64 = u64::MAX;

/// What reading a state takes, and what the walk found of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Read {
    /// What the walk found of the state.
    pub(crate) walked: Walked,
    /// The steps the library takes to read it: counted exactly up to the count asked
    /// for, and past it no further than is needed to know that it is past.
    pub(crate) steps: u64,
    /// The most steps its reading may take once one more client has written into it
    /// ([`Replay::ahead`]).
    pub(crate) ahead: u64,
    /// Where each client's changes end in it, by the lengths counted here.
    pub(crate) ends: Vec<Id>,
    /// Whether any change in the state used non-YATA origins (e.g. `left == None` before
    /// a non-head right neighbour, or a right neighbour unreachable from `left` through
    /// conflicting items), requiring a settle re-read rather than skipping Passes 7–10.
    pub(crate) needs_settle: bool,
}

/// Whether [`Replay`] enforces strict origin placement checks alongside counting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OriginPolicy {
    /// Models raw `yrs` placement without rejecting misplaced origins (used by
    /// raw-equivalence tests and public step queries).
    Raw,
    /// Refuses misplaced origins (`Refusal::Origin`): dangling/non-item neighbours,
    /// non-type parents, cross-parent or cross-member neighbours, and identical or
    /// inverted neighbours within the same change/squashable client run.
    Strict,
}

/// Whether [`Replay::run`] resolves linked-list conflicts to count reading steps or
/// only tracks parent/member placement in O(N) time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepsMode {
    Count(u64),
    Skip,
}

/// Counts the steps the library takes to read `state` into an empty document, exactly
/// up to `stop_past` and no further than a little past it.
///
/// # Errors
///
/// Returns why the state must not be handed to the library ([`scan::check`]), and
/// [`Refusal::Gap`] for a state that is no whole document: one whose changes name
/// changes it does not hold, or each other in a ring, which the library would leave
/// waiting.
///
/// [`scan::check`]: crate::scan::check
pub(crate) fn count(state: &[u8], stop_past: u64) -> Result<Read, Refusal> {
    count_with(state, OriginPolicy::Raw, StepsMode::Count(stop_past))
}

/// Validates every change's origins and parent in `state` in linear time without
/// walking conflict lists (for limits with `reading_steps: None`).
pub(crate) fn check_origins(state: &[u8]) -> Result<Read, Refusal> {
    count_with(state, OriginPolicy::Strict, StepsMode::Skip)
}

fn count_with(state: &[u8], origins: OriginPolicy, steps: StepsMode) -> Result<Read, Refusal> {
    let (walked, mut replay) = Replay::read(state, origins)?;
    replay.run(steps)?;
    Ok(Read {
        walked,
        steps: replay.steps(),
        ahead: replay.ahead(),
        ends: replay.ends(),
        needs_settle: replay.needs_settle,
    })
}

/// What a change holds, as far as the reading asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holds {
    /// A stretch that was collected: no item.
    Collected,
    /// Deleted content, which is the parent of nothing.
    Deleted,
    /// Letters, which are no parent.
    Letters,
    /// Values, which are no parent either.
    Values,
    /// A shared type, which may be a parent.
    Type,
    /// What is one place long and is no shared type (bytes, embed, formatting).
    One,
}

impl Holds {
    /// Whether `yrs` may squash adjacent items of this content of the same client into
    /// a single block (exposing the double-split bug if `right_origin <= origin`).
    fn is_squashable(self) -> bool {
        matches!(self, Self::Letters | Self::Values | Self::Deleted)
    }
}

/// Where a change says it belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// With the neighbours it names.
    Neighbours,
    /// In a root, by its number.
    Root(u32),
    /// In a shared type, by the packed identifier of the change that made it.
    Item(u64),
}

/// Whether the library has taken a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// Not yet.
    Waiting,
    /// As an item, in a list.
    Item,
    /// As no item: it was collected, or has no parent.
    Gone,
}

/// A change of the state, or a piece of one that changes of the state cut it into.
#[derive(Debug, Clone)]
struct Piece {
    /// Its client, by its number here.
    client: u32,
    begin: u32,
    end: u32,
    /// The neighbours the change names, packed.
    origin: u64,
    right_origin: u64,
    named: Named,
    /// The member the change says it is a value of, by its number.
    member: u32,
    holds: Holds,
    /// Whether it is a piece of the change before it, and no first piece.
    continues: bool,
    /// Whether the library has cut its change where this piece begins.
    cut: bool,
    taken: Taken,
    /// The pieces next to it in its list.
    left: u32,
    right: u32,
    /// The list it is in: the branch, and the member it is a value of.
    parent: u32,
    sub: u32,
    /// Its first child, if it is a shared type.
    start: u32,
    /// The item its left neighbour lies in, found as it was taken.
    origin_item: u32,
    /// The marks of the last walk that went past it ([`Replay::mark`]).
    before: u32,
    conflicting: u32,
    /// Monotonic group ID for pieces of the same wire change or contiguous squashable
    /// client run, so inverted same-block origins are caught in O(1).
    group: u32,
}

/// The changes of one client.
#[derive(Debug, Clone, Copy)]
struct Run {
    /// Its pieces, by their numbers; none where `first` is [`NONE`].
    first: u32,
    after: u32,
    /// The piece the library takes next.
    next: u32,
    /// The clock after the last change the library has taken.
    clock: u32,
    /// Whether the library has begun to take its changes in their turn: a change that
    /// waits for one of them then waits for good.
    started: bool,
    /// Whether one of its changes waits on the stack.
    stacked: bool,
}

impl Run {
    const EMPTY: Self = Self {
        first: NONE,
        after: 0,
        next: 0,
        clock: 0,
        started: false,
        stacked: false,
    };

    fn is_empty(&self) -> bool {
        self.first == NONE
    }
}

/// The reading of a state.
#[derive(Debug)]
struct Replay<'bytes> {
    pieces: Vec<Piece>,
    /// The identifier of each client, by its number here.
    clients: Vec<u64>,
    /// The changes of each client, by its number.
    runs: Vec<Run>,
    /// The first child of each root.
    roots: Vec<u32>,
    /// The value each member of a branch has: the last of its list.
    members: HashMap<(u32, u32), u32>,
    /// The changes that wait for another client's.
    stack: Vec<u32>,
    /// The last mark given out ([`Self::mark`]).
    marks: u32,
    /// Changes walked past.
    walked: u64,
    /// Entries of the stack looked through.
    looked: u64,
    /// Changes moved for cuts.
    moved: u64,
    /// Places of changes copied for cuts.
    copied: u64,
    /// What the emptied sets had held.
    emptied: u64,
    origins: OriginPolicy,
    /// Set when any piece uses non-YATA origins so live takes fall back to a settle pass.
    needs_settle: bool,
    names: Names<'bytes>,
}

/// The numbers of the clients, roots and members a state names.
#[derive(Debug, Default)]
struct Names<'bytes> {
    clients: HashMap<u64, u32>,
    roots: HashMap<&'bytes [u8], u32>,
    members: HashMap<&'bytes [u8], u32>,
}

fn number_in<Key: std::hash::Hash + Eq>(numbers: &mut HashMap<Key, u32>, key: Key) -> u32 {
    let next = small(numbers.len());
    *numbers.entry(key).or_insert(next)
}

/// A count as a number of 32 bits: a state has fewer changes than bytes, and no state
/// read here has 4 GiB.
fn small(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(NONE)
}

fn index(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

fn clock(clock: u64) -> u32 {
    // A clock is at most u32::MAX here (`scan::id`); state clocks are at most 31 bits.
    u32::try_from(clock).unwrap_or(u32::MAX)
}

fn unpack(id: u64) -> (u32, u32) {
    (
        u32::try_from(id >> 32).unwrap_or(NONE),
        u32::try_from(id & 0xffff_ffff).unwrap_or(u32::MAX),
    )
}
