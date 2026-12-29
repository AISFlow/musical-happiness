//! The lists of a document and of an update for it, and what the changes of the update are
//! charged for the lists they go into.

use std::collections::HashMap;

use super::{Clocks, Placed, Standing, is_item};
use crate::scan::{self, Change, Id, Parent, Refusal};

/// Where a change belongs, as far as is known of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// In the list of another change, by its number: the neighbour it names.
    With(usize),
    /// In a list, by its number.
    In(usize),
    /// In none: it was collected, or names a neighbour that is no item.
    Nowhere,
}

/// How much of a list there is.
#[derive(Debug, Clone, Copy, Default)]
struct Size {
    /// The changes of the document in it.
    held: u64,
    /// The changes of the update that go into it.
    coming: u64,
    /// The neighbours in it that changes of the update name: each may cut a change
    /// of it in two.
    cuts: u64,
}

/// The lists of a document and of an update for it: the changes of the document come
/// first, by their numbers, and those of the update after them.
#[derive(Debug)]
pub(super) struct Lists<'placed, 'bytes> {
    held: &'placed Clocks,
    sent: &'placed Placed<'bytes>,
    places: Vec<Place>,
    sizes: Vec<Size>,
    /// For each change, the item that covers the left neighbour it names: what the
    /// library places it after.
    lefts: Vec<Option<usize>>,
    /// For each change, the place it names to its left.
    left_places: Vec<Option<Id>>,
    /// For each change, the weight of what stands below it ([`weights`]).
    weights: Vec<Weight>,
}

/// The lists by what their first changes name: a parent, and a member of it for the
/// values of an attribute.
type Named<'bytes> = HashMap<(Parent<'bytes>, Option<&'bytes [u8]>), usize>;

impl<'placed, 'bytes> Lists<'placed, 'bytes> {
    pub(super) fn of(
        state: &'bytes [u8],
        held: &'placed Clocks,
        sent: &'placed Placed<'bytes>,
    ) -> Result<Self, Refusal> {
        let all = held.begins.len() + sent.changes.len();
        let mut lists = Self {
            held,
            sent,
            places: Vec::with_capacity(all),
            sizes: Vec::new(),
            lefts: Vec::with_capacity(all),
            left_places: Vec::with_capacity(all),
            weights: Vec::new(),
        };
        let mut named = Named::new();
        scan::walk(state, |_, change| {
            let place = lists.named_place(change, &mut named);
            let left = lists.left_of(change);
            lists.places.push(place);
            lists.lefts.push(left);
            lists.left_places.push(change.left);
        })?;
        for (change, standing) in sent.changes.iter().zip(&sent.standings) {
            let (place, left) = match standing {
                Standing::Left => (Place::Nowhere, None),
                Standing::Follows | Standing::Walks => {
                    (lists.named_place(change, &mut named), lists.left_of(change))
                }
            };
            lists.places.push(place);
            lists.lefts.push(left);
            lists.left_places.push(change.left);
        }
        lists.sizes = vec![Size::default(); named.len()];
        let cuts = lists.count();
        lists.weights = weights(&lists.lefts, &cuts);
        Ok(lists)
    }

    /// Counts what each list holds and has coming, and how often the changes of the
    /// update name each change as a neighbour: the cuts of each.
    pub(super) fn count(&mut self) -> Vec<u64> {
        let held = self.held.begins.len();
        for number in 0..held {
            if let Some(list) = self.list_of(number) {
                self.sizes[list].held += 1;
            }
        }
        let mut cuts = vec![0_u64; self.places.len()];
        let sent = self.sent;
        for (at, change) in sent.changes.iter().enumerate() {
            if sent.standings[at] == Standing::Left {
                continue;
            }
            if let Some(list) = self.list_of(held + at) {
                self.sizes[list].coming += 1;
            }
            for neighbour in [change.left, change.right].into_iter().flatten() {
                let Some(number) = self.item_of(neighbour) else {
                    continue;
                };
                cuts[number] += 1;
                if let Some(list) = self.list_of(number) {
                    self.sizes[list].cuts += 1;
                }
            }
        }
        cuts
    }

    /// The number of the item that covers the place of an identifier, in the document
    /// or among the changes of the update that come.
    fn item_of(&self, id: Id) -> Option<usize> {
        match self.held.block_of(id) {
            Some(at) => self.held.items[at].then_some(at),
            None => Some(self.held.begins.len() + self.sent.new_item_of(id)?),
        }
    }

    /// The item a change names to its left, if it is an item.
    fn left_of(&self, change: &Change<'bytes>) -> Option<usize> {
        if !is_item(change) {
            return None;
        }
        self.item_of(change.left?)
    }

    /// Where a change says it belongs: with the neighbour it names, the left one
    /// before the right one as the library takes its parent from them, or in the list
    /// of the parent it names.
    fn named_place(&self, change: &Change<'bytes>, named: &mut Named<'bytes>) -> Place {
        if !is_item(change) {
            return Place::Nowhere;
        }
        let neighbour = [change.left, change.right]
            .into_iter()
            .flatten()
            .find_map(|id| self.item_of(id));
        match (neighbour, change.parent) {
            (Some(number), _) => Place::With(number),
            (None, Some(parent)) => {
                let lists = named.len();
                Place::In(*named.entry((parent, change.member)).or_insert(lists))
            }
            (None, None) => Place::Nowhere,
        }
    }

    /// The list a change is in, found through the neighbours it names, and noted for
    /// every change on the way.
    fn list_of(&mut self, number: usize) -> Option<usize> {
        let mut passed = Vec::new();
        let mut at = number;
        let list = loop {
            match self.places.get(at).copied() {
                Some(Place::In(list)) => break Some(list),
                Some(Place::Nowhere) | None => break None,
                Some(Place::With(neighbour)) => {
                    // In no list until its list is found: changes of an update that
                    // name each other through their neighbours, which the library
                    // places nowhere, are met again here and are in none.
                    self.places[at] = Place::Nowhere;
                    passed.push(at);
                    at = neighbour;
                }
            }
        };
        let found = list.map_or(Place::Nowhere, Place::In);
        for number in passed {
            self.places[number] = found;
        }
        list
    }

    /// What the library may walk past to place a change after the left neighbour it
    /// names: the pieces of that neighbour after the place named and the changes below
    /// it, but for the change itself and what stands below it, which come after it,
    /// what stands below the right neighbour the walk stops at ([`Self::below_right`]),
    /// and the change it stops at. `None` where that is not known: it names no item to
    /// its left, or changes name each other in a ring.
    fn below_left(&self, number: usize) -> Option<u64> {
        let left = self.lefts[number]?;
        match (self.weights[left], self.weights[number]) {
            (Weight::Of(whole), Weight::Of(own)) => Some(
                whole
                    .saturating_sub(own)
                    .saturating_sub(self.below_right(number, left))
                    .saturating_add(1),
            ),
            _ => None,
        }
    }

    /// The weight of what stands below the right neighbour a change names, where the
    /// walk that places the change stops at that neighbour before any of it: the
    /// neighbour names the same place to its left as the change, so that it stands
    /// below the same change, and begins at the place the change names, so that no
    /// piece of it is cut off before. 0 where it is not so.
    fn below_right(&self, number: usize, left: usize) -> u64 {
        let held = self.held.begins.len();
        let Some(change) = number
            .checked_sub(held)
            .and_then(|at| self.sent.changes.get(at))
        else {
            return 0;
        };
        let (Some(left_place), Some(right_place)) = (change.left, change.right) else {
            return 0;
        };
        let Some(right) = self.item_of(right_place) else {
            return 0;
        };
        let begins = match right.checked_sub(held) {
            Some(at) => self.sent.clocks.begins[at],
            None => self.held.begins[right],
        };
        let stops_there = right != left
            && right != number
            && begins == right_place.1
            && self.left_places[right] == Some(left_place);
        match self.weights[right] {
            Weight::Of(weight) if stops_there => weight,
            Weight::Of(_) | Weight::Unknown => 0,
        }
    }

    /// What the changes of the update are charged: one step each that follows a
    /// change of its own update alone, and each other the list it goes into or, if it
    /// is less, what stands below the neighbour it names to its left.
    pub(super) fn charge(mut self) -> u64 {
        let held = self.held.begins.len();
        let sent = self.sent;
        let mut charged = 0_u64;
        for (at, standing) in sent.standings.iter().enumerate() {
            let steps = match standing {
                Standing::Left => 0,
                Standing::Follows => 1,
                Standing::Walks => {
                    let through = self.list_of(held + at).map_or(0, |list| {
                        let size = self.sizes[list];
                        size.held
                            .saturating_add(size.coming)
                            .saturating_add(size.cuts)
                    });
                    self.below_left(held + at)
                        .map_or(through, |below| below.min(through))
                }
            };
            charged = charged.saturating_add(steps);
        }
        charged
    }
}

/// The weight of what stands below a change: itself, the pieces the changes of an
/// update may cut it into, and the weights of the changes that name it to their left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    Of(u64),
    /// In a ring of changes that name each other to their left, or with one below it:
    /// the library places none of the ring.
    Unknown,
}

/// The weight of each change ([`Weight`]), by the item each names to its left and the
/// cuts of each: added up from the changes no change names, so that every change is
/// read once.
fn weights(lefts: &[Option<usize>], cuts: &[u64]) -> Vec<Weight> {
    let mut weights: Vec<u64> = cuts.iter().map(|cuts| cuts.saturating_add(1)).collect();
    // How many of the changes that name each one to their left are not added yet.
    let mut waiting = vec![0_u32; lefts.len()];
    for left in lefts.iter().flatten() {
        waiting[*left] += 1;
    }
    let mut ready: Vec<usize> = (0..lefts.len()).filter(|at| waiting[*at] == 0).collect();
    while let Some(at) = ready.pop() {
        let Some(left) = lefts[at] else {
            continue;
        };
        weights[left] = weights[left].saturating_add(weights[at]);
        waiting[left] -= 1;
        if waiting[left] == 0 {
            ready.push(left);
        }
    }
    weights
        .into_iter()
        .zip(waiting)
        .map(|(weight, waiting)| {
            if waiting == 0 {
                Weight::Of(weight)
            } else {
                Weight::Unknown
            }
        })
        .collect()
}
