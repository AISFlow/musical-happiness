//! What a rollup of linked cards gathers ([`RollupSource::Relation`]): the cards a
//! relation of the board names, on the board itself or on the one it is paired with.
//!
//! Which property of them it reads is looked up when they are read and never when the
//! board is stored: another board changes, goes, or is one its reader does not read,
//! without this board being told. Then the rollup comes to nothing. Only what cards store
//! is gathered, never what another board computes, so no circle runs across boards.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

use super::board::{BoardCards, CardSource, ComputedCard, stored_value};
use super::rollup::{RollupAggregate, RollupSettings, RollupSource};
use crate::JsonMap;
use crate::board_ops::{DoneWhen, is_card_done};
use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::container::Container;
use crate::formula::{FormulaFault, FormulaValue};
use crate::relation::relation_link_card;

/// The most cards of other boards that the rollups of one board gather together: as many
/// as a board holds.
pub const LINKED_CARDS_MAX: usize = 10_000;

/// The most identifiers that are looked for as those cards. A link stays when its card
/// goes to the trash, so that more may be named than there are; what is looked for is
/// bounded all the same.
pub const LINKED_NAMES_MAX: usize = 5 * LINKED_CARDS_MAX;

/// What is read of a board whose cards relations of another board name.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkedBoard {
    /// What rollups gather of it.
    Read {
        /// Its card properties.
        definitions: Vec<CardPropertyDefinition>,
        /// Its rule of done, which `completedPercent` counts by.
        done_when: Option<DoneWhen>,
        /// The named cards that are on it and are no templates.
        cards: Vec<CardSource>,
    },
    /// Nothing: with those of the boards before it, its named cards are more than
    /// [`LINKED_CARDS_MAX`], or its links name more than [`LINKED_NAMES_MAX`], and a part
    /// of them is not shown as the whole.
    TooMany,
}

/// The boards linked cards are on, by identifier. One that is gone, or that the reader
/// does not read, is not here: nothing tells the two apart.
pub type LinkedBoards = HashMap<String, LinkedBoard>;

/// The relation property a rollup of linked cards gathers by.
fn relation_of<'d>(
    settings: &RollupSettings,
    definitions: &'d [CardPropertyDefinition],
) -> Option<&'d CardPropertyDefinition> {
    let id = settings.relation_property_id.as_deref()?;
    definitions.iter().find(|definition| {
        settings.source == RollupSource::Relation
            && definition.id == id
            && definition.property_type == PropertyType::Relation
    })
}

/// The rollups among `definitions` of the cards of a board their relation is paired with,
/// each with that board and the relation.
fn paired_rollups(
    definitions: &[CardPropertyDefinition],
) -> impl Iterator<Item = (&str, &CardPropertyDefinition, &RollupSettings)> {
    definitions.iter().filter_map(|definition| {
        let settings = definition.rollup.as_ref()?;
        let relation = relation_of(settings, definitions)?;
        Some((relation.paired_board_id.as_deref()?, relation, settings))
    })
}

/// The boards other than `own_id` whose cards the rollups among `definitions`, those of
/// the board `own_id`, gather. A relation may be paired with its own board, whose cards
/// are read already.
#[must_use]
pub fn rolled_up_boards<'d>(
    definitions: &'d [CardPropertyDefinition],
    own_id: &str,
) -> BTreeSet<&'d str> {
    paired_rollups(definitions)
        .map(|(board, ..)| board)
        .filter(|board| *board != own_id)
        .collect()
}

/// Whether the rollups among `definitions` read what the cards of `board` store, and not
/// only that the cards are there and when they were made and changed.
#[must_use]
pub fn reads_stored_values(definitions: &[CardPropertyDefinition], board: &Container) -> bool {
    paired_rollups(definitions)
        .filter(|(id, ..)| *id == board.id)
        .any(|(_, _, settings)| match settings.aggregate {
            RollupAggregate::CompletedPercent => board.done_when.is_some(),
            _ => gathered(settings, &board.card_properties).is_some_and(|property| {
                matches!(
                    property.property_type,
                    PropertyType::Number | PropertyType::Date
                )
            }),
        })
}

/// The cards of the board `board_id` that `cards` name in the relations the rollups among
/// `definitions` gather by; `None` for more than `at_most`.
#[must_use]
pub fn linked_card_ids<'s>(
    definitions: &'s [CardPropertyDefinition],
    cards: &'s [CardSource],
    board_id: &str,
    at_most: usize,
) -> Option<HashSet<&'s str>> {
    let relations: BTreeSet<&str> = paired_rollups(definitions)
        .filter(|(board, ..)| *board == board_id)
        .map(|(_, relation, _)| relation.id.as_str())
        .collect();
    let mut named = HashSet::new();
    for card in cards {
        for relation in &relations {
            named.extend(named_cards(&card.properties, relation).filter(|id| crate::is_id(id)));
        }
        if named.len() > at_most {
            return None;
        }
    }
    Some(named)
}

/// The cards a card's value of the property `relation` names.
fn named_cards<'v>(properties: &'v JsonMap, relation: &str) -> impl Iterator<Item = &'v str> {
    properties
        .0
        .get(relation)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(relation_link_card)
}

/// Whether an aggregate of cards gathers a stored value of this kind.
fn gathers(aggregate: RollupAggregate, kind: PropertyType) -> bool {
    match kind {
        PropertyType::Number => true,
        PropertyType::Date | PropertyType::CreatedTime | PropertyType::UpdatedTime => {
            matches!(aggregate, RollupAggregate::Min | RollupAggregate::Max)
        }
        _ => false,
    }
}

/// The property of linked cards that the rollup `settings` gathers, among the
/// `definitions` of their board.
fn gathered<'d>(
    settings: &RollupSettings,
    definitions: &'d [CardPropertyDefinition],
) -> Option<&'d CardPropertyDefinition> {
    let id = settings.property_id.as_deref()?;
    definitions.iter().find(|definition| {
        definition.id == id && gathers(settings.aggregate, definition.property_type)
    })
}

/// The cards one rollup gathers from, read once for all the cards of its board.
pub(super) enum Links<'b> {
    /// It gathers nothing: the board of the linked cards is not there for the reader, or
    /// has no property the aggregate gathers by that identifier.
    Nowhere,
    /// More cards than are read, by this relation.
    TooMany(&'b str),
    /// The cards there are.
    On(LinkedCards<'b>),
}

/// The cards a relation may name, with what one rollup reads of each.
pub(super) struct LinkedCards<'b> {
    relation: &'b str,
    /// Where each card is among `values` and `done`, by its identifier.
    places: HashMap<&'b str, usize>,
    /// The value of the rollup's property on each, or nothing where it reads none.
    values: Vec<FormulaValue>,
    /// Whether each is done; `None` for an aggregate that does not ask, or a board
    /// without a rule of done.
    done: Option<Vec<bool>>,
}

impl<'b> Links<'b> {
    /// What the rollup `settings` of `board` gathers from.
    pub(super) fn of(settings: &RollupSettings, board: &BoardCards<'b>) -> Self {
        let Some(relation) = relation_of(settings, board.definitions) else {
            return Self::Nowhere;
        };
        let paired = relation.paired_board_id.as_deref();
        let Some(other) = paired.filter(|paired| *paired != board.id) else {
            let own = (board.definitions, board.done_when);
            return Self::on(settings, &relation.id, own, board.cards.iter().copied());
        };
        match board.linked.get(other) {
            None => Self::Nowhere,
            Some(LinkedBoard::TooMany) => Self::TooMany(&relation.id),
            Some(LinkedBoard::Read {
                definitions,
                done_when,
                cards,
            }) => {
                let of_other = (definitions.as_slice(), done_when.as_ref());
                let cards = cards.iter().map(CardSource::as_computed);
                Self::on(settings, &relation.id, of_other, cards)
            }
        }
    }

    fn on(
        settings: &RollupSettings,
        relation: &'b str,
        (definitions, done_when): (&[CardPropertyDefinition], Option<&DoneWhen>),
        cards: impl Iterator<Item = ComputedCard<'b>>,
    ) -> Self {
        let property = gathered(settings, definitions);
        if settings.property_id.is_some() && property.is_none() {
            return Self::Nowhere;
        }
        let rule = done_when.filter(|_| settings.aggregate == RollupAggregate::CompletedPercent);
        let mut linked = LinkedCards {
            relation,
            places: HashMap::new(),
            values: Vec::new(),
            done: rule.map(|_| Vec::new()),
        };
        for (at, card) in cards.enumerate() {
            linked.places.insert(card.id, at);
            let value = property.map_or_default(|definition| stored_value(definition, &card));
            linked.values.push(value);
            if let Some(done) = &mut linked.done {
                done.push(is_card_done(card.properties, definitions, rule));
            }
        }
        Self::On(linked)
    }

    /// What the rollup `settings` comes to for `card`, of the cards it names.
    pub(super) fn gather(
        &self,
        settings: &RollupSettings,
        card: &ComputedCard<'_>,
    ) -> FormulaValue {
        match self {
            Self::Nowhere => FormulaValue::Empty,
            Self::TooMany(relation) => {
                if named_cards(card.properties, relation).next().is_some() {
                    FormulaValue::Fault(FormulaFault::TooManyLinks)
                } else {
                    settings.of_cards(&[], None)
                }
            }
            Self::On(linked) => {
                let mut places: Vec<usize> = named_cards(card.properties, linked.relation)
                    .filter_map(|id| linked.places.get(id).copied())
                    .collect();
                // In the order of the cards, so that a sum of floats is always the same.
                places.sort_unstable();
                places.dedup();
                let values: Vec<FormulaValue> =
                    places.iter().map(|at| linked.values[*at].clone()).collect();
                let done: Option<Vec<bool>> = linked
                    .done
                    .as_ref()
                    .map(|done| places.iter().map(|at| done[*at]).collect());
                settings.of_cards(&values, done.as_deref())
            }
        }
    }
}

#[cfg(test)]
mod tests;
