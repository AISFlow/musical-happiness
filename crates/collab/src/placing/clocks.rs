//! Where the changes of a state or an update begin, client by client, and what a cut inside
//! each is charged.

use crate::scan::{self, Change, Content, Id, Refusal};

use super::VALUE_PLACES;

/// What a cut inside a change is charged a place of it, by what the change holds:
/// letters each one, values [`VALUE_PLACES`]. Deleted content and what was collected
/// are cut by their length alone, and what is one place long is never cut inside.
fn cut_charge(content: &Content<'_>) -> u64 {
    match content {
        Content::Letters(_) => 1,
        Content::Values(_) => VALUE_PLACES,
        Content::Collected(_) | Content::Deleted(_) | Content::Type | Content::One => 0,
    }
}

/// The changes of one client in a state or an update: the clocks they cover, and
/// which they are among all the changes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Run {
    pub(super) client: u64,
    pub(super) begin: u64,
    pub(super) end: u64,
    /// The numbers of its first change and of the change after its last.
    first: usize,
    after: usize,
}

/// Where the changes of a state or an update begin, in the order they are written: a
/// change is found by an identifier of any place it covers.
#[derive(Debug)]
pub(super) struct Clocks {
    /// By client. A state or an update has one run a client.
    runs: Vec<Run>,
    pub(super) begins: Vec<u64>,
    /// The clock after the last place of each.
    pub(super) ends: Vec<u64>,
    /// Whether each is an item: not a stretch that was collected.
    pub(super) items: Vec<bool>,
    /// What a cut inside each is charged a place of it ([`cut_charge`]).
    cut_charges: Vec<u64>,
}

impl Clocks {
    /// Reads where the changes of a state or an update begin, and hands `each` every
    /// one. `as_the_library` says of each client's run whether the library read it as
    /// far.
    pub(super) fn read<'bytes>(
        bytes: &'bytes [u8],
        mut each: impl FnMut(Id, &Change<'bytes>),
        as_the_library: impl Fn(&Run) -> bool,
    ) -> Result<Self, Refusal> {
        let mut clocks = Self {
            runs: Vec::new(),
            begins: Vec::new(),
            ends: Vec::new(),
            items: Vec::new(),
            cut_charges: Vec::new(),
        };
        scan::walk(bytes, |(client, clock), change| {
            let end = clock.saturating_add(change.content.length());
            let number = clocks.begins.len();
            match clocks.runs.last_mut() {
                Some(run) if run.client == client => {
                    run.end = end;
                    run.after = number + 1;
                }
                _ => clocks.runs.push(Run {
                    client,
                    begin: clock,
                    end,
                    first: number,
                    after: number + 1,
                }),
            }
            clocks.begins.push(clock);
            clocks.ends.push(end);
            clocks.items.push(is_item(change));
            clocks.cut_charges.push(cut_charge(&change.content));
            each((client, clock), change);
        })?;
        // A length counted otherwise than the library counts it would find every later
        // change of that client under the wrong identifiers.
        if !clocks.runs.iter().all(as_the_library) {
            return Err(Refusal::Lengths);
        }
        clocks.runs.sort_unstable_by_key(|run| run.client);
        Ok(clocks)
    }

    /// The change that covers the place of an identifier, by its number among these.
    pub(super) fn block_of(&self, (client, clock): Id) -> Option<usize> {
        let run = self
            .runs
            .binary_search_by_key(&client, |run| run.client)
            .ok()
            .map(|at| self.runs[at])?;
        if !(run.begin..run.end).contains(&clock) {
            return None;
        }
        // The last change of the run that begins at or before the clock; changes of no
        // length before it begin there as well and cover nothing.
        let within = self.begins[run.first..run.after].partition_point(|begin| *begin <= clock);
        within.checked_sub(1).map(|at| run.first + at)
    }

    /// What a cut before the place of an identifier is charged, where it falls inside
    /// one of these changes and not at its start: the length of the change, by what it
    /// holds.
    pub(super) fn cut_inside(&self, id: Id) -> Option<u64> {
        let at = self.block_of(id)?;
        let begin = self.begins[at];
        (begin < id.1).then(|| {
            self.ends[at]
                .saturating_sub(begin)
                .saturating_mul(self.cut_charges[at])
        })
    }
}

pub(super) fn is_item(change: &Change<'_>) -> bool {
    !matches!(change.content, Content::Collected(_))
}
