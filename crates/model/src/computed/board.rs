//! The computed values of a board's cards ([`BoardComputed`]): every computed property
//! of the plan, for every card, in the plan's order.

use std::collections::{BTreeMap, HashMap};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::linked::LinkedBoards;
use super::{ComputedPlan, RollupAggregate, RollupSource, Step};
use crate::JsonMap;
use crate::board_ops::{DoneWhen, is_card_done};
use crate::card_property::{CardPropertyDefinition, CardPropertyError, PropertyType};
use crate::formula::{Clock, ComputedValue, DatePoint, FormulaFault, FormulaValue};

/// How many bytes a board's computed values may occupy together, at most: every non-empty
/// cell charges a fixed per-cell overhead, and a text charges its UTF-8 length on top. A
/// text that does not fit while room for a fault remains becomes
/// [`FormulaFault::TextTooLong`]; once the budget is spent, remaining cells are omitted so
/// large boards cannot exhaust server memory.
pub const COMPUTED_TEXT_BYTES: usize = 16 * 1024 * 1024;

/// Byte weight charged for every emitted computed cell (number, boolean, date, fault, or
/// the framing around a text value) against [`COMPUTED_TEXT_BYTES`].
pub(super) const CELL_OVERHEAD_BYTES: usize = 32;

/// A card as its computed values are made of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedCard<'c> {
    /// Its identifier.
    pub id: &'c str,
    /// The card it is a sub-card of; empty for a card on the board's top level.
    pub parent_id: &'c str,
    /// Its stored property values.
    pub properties: &'c JsonMap,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// A card as the store reads it for its computed values ([`ComputedCard`] borrows it).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CardSource {
    /// Its identifier.
    pub id: String,
    /// The card it is a sub-card of; empty for a card on the board's top level.
    pub parent_id: String,
    /// Its stored property values.
    pub properties: JsonMap,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

impl CardSource {
    /// The card as its computed values are made of it.
    #[must_use]
    pub fn as_computed(&self) -> ComputedCard<'_> {
        ComputedCard {
            id: &self.id,
            parent_id: &self.parent_id,
            properties: &self.properties,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// What the store reads of a board for its computed values, in one snapshot: its card
/// properties and rule of done, its cards that are no templates, the milliseconds the
/// reader alone logged on each of them in finished time entries (another's time entries
/// are theirs: no rollup shows them), and what the reader reads of the cards of other
/// boards that its rollups gather.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardSource {
    /// The board's identifier.
    pub id: String,
    /// The board's card properties.
    pub definitions: Vec<CardPropertyDefinition>,
    /// The board's rule of done.
    pub done_when: Option<DoneWhen>,
    /// The cards, oldest first.
    pub cards: Vec<CardSource>,
    /// The reader's logged milliseconds by card identifier; a card not here has none.
    pub logged: HashMap<String, i64>,
    /// The boards the linked cards are on, as far as the reader reads them.
    pub linked: LinkedBoards,
}

/// What a board's computed values are made of.
#[derive(Debug, Clone, Copy)]
pub struct BoardCards<'b> {
    /// The board's identifier, by which a relation may be paired with the board itself.
    pub id: &'b str,
    /// The board's card properties.
    pub definitions: &'b [CardPropertyDefinition],
    /// The board's rule of done, which `completedPercent` counts by.
    pub done_when: Option<&'b DoneWhen>,
    /// Its cards, sub-cards among them: every one whose rollups are asked for, and every
    /// sub-card of those.
    pub cards: &'b [ComputedCard<'b>],
    /// The milliseconds the reader logged on each card, by its identifier; a card not
    /// here has none.
    pub logged: &'b HashMap<String, i64>,
    /// The boards the linked cards are on, as far as the reader reads them.
    pub linked: &'b LinkedBoards,
    /// The reader's clock and time zone.
    pub clock: Clock<'b>,
}

/// The values a board's server computes for its cards: by card, by property, each card's
/// formulas and rollups that come to something (a property that comes to nothing for a
/// card is left out of it, and a card without any is left out).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardComputed {
    /// By card identifier, by property identifier.
    pub cards: BTreeMap<String, BTreeMap<String, ComputedValue>>,
}

impl BoardSource {
    /// The computed values of the board's cards, for a reader whose clock is `clock`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the board's computed properties
    /// ([`ComputedPlan::of`]): none for a board as it is stored.
    pub fn evaluate(&self, clock: Clock<'_>) -> Result<BoardComputed, CardPropertyError> {
        let plan = ComputedPlan::of(&self.definitions)?;
        if plan.is_empty() {
            return Ok(BoardComputed::default());
        }
        let cards = self.computed_cards();
        Ok(plan.evaluate(&self.with(&self.definitions, &cards, clock)))
    }

    /// The board's cards as its computed values are made of them.
    pub(super) fn computed_cards(&self) -> Vec<ComputedCard<'_>> {
        self.cards.iter().map(CardSource::as_computed).collect()
    }

    /// What the values of `cards`, its cards, are made of where its properties are
    /// `definitions`.
    pub(super) fn with<'b>(
        &'b self,
        definitions: &'b [CardPropertyDefinition],
        cards: &'b [ComputedCard<'b>],
        clock: Clock<'b>,
    ) -> BoardCards<'b> {
        BoardCards {
            id: &self.id,
            definitions,
            done_when: self.done_when.as_ref(),
            cards,
            logged: &self.logged,
            linked: &self.linked,
            clock,
        }
    }
}

impl ComputedPlan {
    /// The computed values of the board's cards, every property of the plan for every
    /// card of `board`, as [`FormulaValue`]s by card and by property; their texts within
    /// [`COMPUTED_TEXT_BYTES`] together.
    #[must_use]
    pub fn values(&self, board: &BoardCards<'_>) -> Vec<HashMap<String, FormulaValue>> {
        self.values_within(board, COMPUTED_TEXT_BYTES)
    }

    /// [`Self::values`], with all emitted cells within `budget_bytes` together, in the
    /// order they are computed.
    pub(super) fn values_within(
        &self,
        board: &BoardCards<'_>,
        budget_bytes: usize,
    ) -> Vec<HashMap<String, FormulaValue>> {
        let mut left = budget_bytes;
        let mut computed: Vec<HashMap<String, FormulaValue>> =
            vec![HashMap::new(); board.cards.len()];
        if self.steps.is_empty() || left < CELL_OVERHEAD_BYTES {
            return computed;
        }
        let place: HashMap<&str, usize> = board
            .cards
            .iter()
            .enumerate()
            .map(|(at, card)| (card.id, at))
            .collect();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); board.cards.len()];
        for (at, card) in board.cards.iter().enumerate() {
            if let Some(&parent) = place.get(card.parent_id)
                && parent != at
            {
                children[parent].push(at);
            }
        }
        let definitions: HashMap<&str, &CardPropertyDefinition> = board
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        'steps: for step in &self.steps {
            let links = step.links(board);
            for at in 0..board.cards.len() {
                if left < CELL_OVERHEAD_BYTES {
                    break 'steps;
                }
                let value = match (&links, step) {
                    (Some(links), Step::Rollup { settings, .. }) => {
                        links.gather(settings, &board.cards[at])
                    }
                    _ => evaluate_step(step, at, board, &definitions, &children[at], &computed),
                };
                let kept = within(value, &mut left);
                if !kept.is_empty() {
                    computed[at].insert(step.id().to_owned(), kept);
                }
            }
        }
        computed
    }

    /// The computed values of the board's cards as the client reads them.
    #[must_use]
    pub fn evaluate(&self, board: &BoardCards<'_>) -> BoardComputed {
        let mut out = BoardComputed::default();
        for (card, values) in board.cards.iter().zip(self.values(board)) {
            let shown: BTreeMap<String, ComputedValue> = values
                .into_iter()
                .filter_map(|(id, value)| value.to_computed().map(|value| (id, value)))
                .collect();
            if !shown.is_empty() {
                out.cards.insert(card.id.to_owned(), shown);
            }
        }
        out
    }
}

/// Evaluates one planned step for card `at`.
fn evaluate_step(
    step: &Step,
    at: usize,
    board: &BoardCards<'_>,
    definitions: &HashMap<&str, &CardPropertyDefinition>,
    children: &[usize],
    computed: &[HashMap<String, FormulaValue>],
) -> FormulaValue {
    let read = |card_index: usize, id: &str| {
        if let Some(value) = computed[card_index].get(id) {
            return value.clone();
        }
        definitions
            .get(id)
            .map_or_default(|definition| stored_value(definition, &board.cards[card_index]))
    };
    match step {
        Step::Formula { formula, .. } => {
            let values: Vec<FormulaValue> =
                formula.properties().iter().map(|id| read(at, id)).collect();
            formula.evaluate(&values, board.clock)
        }
        Step::Rollup { settings, .. } => {
            let property = settings.property_id.as_deref();
            match settings.source {
                RollupSource::SubCards => {
                    let values: Vec<FormulaValue> = property.map_or_default(|id| {
                        children.iter().map(|child| read(*child, id)).collect()
                    });
                    let done: Option<Vec<bool>> = (settings.aggregate
                        == RollupAggregate::CompletedPercent)
                        .then_some(board.done_when)
                        .flatten()
                        .map(|rule| {
                            children
                                .iter()
                                .map(|child| {
                                    is_card_done(
                                        board.cards[*child].properties,
                                        board.definitions,
                                        Some(rule),
                                    )
                                })
                                .collect()
                        });
                    let sized = if property.is_none() {
                        vec![FormulaValue::Empty; children.len()]
                    } else {
                        values
                    };
                    settings.of_cards(&sized, done.as_deref())
                }
                // Gathered from what is read of them once for all the cards (`Links`).
                RollupSource::Relation => FormulaValue::Empty,
                RollupSource::TimeEntries => {
                    let estimate = property.map_or_default(|id| read(at, id));
                    let logged = board.logged.get(board.cards[at].id).copied();
                    settings.of_time(logged, &estimate)
                }
            }
        }
    }
}

/// Byte cost of `value` against the board's output budget: empty values are omitted from
/// the response and cost nothing; every emitted cell charges [`CELL_OVERHEAD_BYTES`], plus
/// the string's UTF-8 length for text.
fn cell_bytes(value: &FormulaValue) -> usize {
    match value {
        FormulaValue::Empty => 0,
        FormulaValue::Text(text) if text.is_empty() => 0,
        FormulaValue::Text(text) => CELL_OVERHEAD_BYTES.saturating_add(text.len()),
        FormulaValue::Number(_)
        | FormulaValue::Bool(_)
        | FormulaValue::Date(_)
        | FormulaValue::Fault(_) => CELL_OVERHEAD_BYTES,
    }
}

/// `value` if it fits in the `left` bytes of the board's output budget; a text that does
/// not fit becomes [`FormulaFault::TextTooLong`] while room for a fault remains; once the
/// budget is spent, any non-empty value becomes [`FormulaValue::Empty`].
fn within(value: FormulaValue, left: &mut usize) -> FormulaValue {
    let size = cell_bytes(&value);
    if size <= *left {
        *left -= size;
        return value;
    }
    if matches!(value, FormulaValue::Text(_)) && *left >= CELL_OVERHEAD_BYTES {
        *left -= CELL_OVERHEAD_BYTES;
        return FormulaValue::Fault(FormulaFault::TextTooLong);
    }
    FormulaValue::Empty
}

/// What a formula reads of a card's stored value of a property: the number a number
/// property's text begins with ([`leading_number`], finite), a checkbox's state, a date
/// value's deadline point (`to` on a range, falling back to `from`, with a whole day of a
/// property whose deadlines end in UTC or Anywhere on Earth as the moment it ends), the
/// card's times, an option's label, the labels of options joined by `, `, and texts as
/// they are.
pub(super) fn stored_value(
    definition: &CardPropertyDefinition,
    card: &ComputedCard<'_>,
) -> FormulaValue {
    let value = card
        .properties
        .0
        .get(&definition.id)
        .unwrap_or(&Value::Null);
    match definition.property_type {
        PropertyType::Number => value
            .as_str()
            .and_then(leading_number)
            .filter(|number| number.is_finite())
            .map_or(FormulaValue::Empty, FormulaValue::number),
        PropertyType::Checkbox => {
            FormulaValue::Bool(matches!(value, Value::Bool(true)) || value.as_str() == Some("true"))
        }
        PropertyType::Date => date_point(value).map_or(FormulaValue::Empty, |point| {
            FormulaValue::Date(match point {
                DatePoint::Day(day) => definition
                    .deadline_tz_mode
                    .day_end_millis(day)
                    .map_or(point, DatePoint::Instant),
                DatePoint::Instant(_) => point,
            })
        }),
        PropertyType::CreatedTime => FormulaValue::Date(DatePoint::Instant(card.created_at)),
        PropertyType::UpdatedTime => FormulaValue::Date(DatePoint::Instant(card.updated_at)),
        PropertyType::Text | PropertyType::Url | PropertyType::Email | PropertyType::Phone => {
            match value.as_str() {
                Some(text) if !text.is_empty() => FormulaValue::text(text.to_owned()),
                _ => FormulaValue::Empty,
            }
        }
        PropertyType::Select | PropertyType::MultiSelect => {
            let chosen: Vec<&str> = match value {
                Value::String(id) => vec![id.as_str()],
                Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let labels: Vec<&str> = chosen
                .into_iter()
                .filter_map(|id| {
                    definition
                        .options
                        .iter()
                        .find(|option| option.id == id)
                        .map(|option| option.label.as_str())
                })
                .collect();
            if labels.is_empty() {
                FormulaValue::Empty
            } else {
                FormulaValue::text(labels.join(", "))
            }
        }
        PropertyType::Person
        | PropertyType::MultiPerson
        | PropertyType::CreatedBy
        | PropertyType::UpdatedBy
        | PropertyType::File
        | PropertyType::Relation
        | PropertyType::Formula
        | PropertyType::Rollup => FormulaValue::Empty,
    }
}

/// The number a number property's text begins with, as the web app reads it
/// (`Number.parseFloat`) and as the store keeps it (a text that begins with a digit,
/// after a sign): `12 kg` is 12, `-1.5e3 m` is −1500, `1.` is 1. `None` for a text that
/// begins with no number.
pub(super) fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim_start();
    let bytes = text.as_bytes();
    let digits_from = |from: usize| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits_from(end);
    end += whole;
    let mut mantissa = whole;
    if bytes.get(end) == Some(&b'.') {
        let fraction = digits_from(end + 1);
        mantissa += fraction;
        if mantissa > 0 {
            end += 1 + fraction;
        }
    }
    if mantissa == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits_from(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    text[..end].parse().ok()
}

/// The deadline point of a date value: its end (`to`) on a range, or its sole point
/// (`from`), matching [`crate::board_ops::extract_card_due_point`].
fn date_point(value: &Value) -> Option<DatePoint> {
    let object = value.as_object()?;
    let target = object.get("to").or_else(|| object.get("from"))?;
    if let Some(day) = target.as_str() {
        return day.parse::<Date>().ok().map(DatePoint::Day);
    }
    target.as_i64().map(DatePoint::Instant)
}
