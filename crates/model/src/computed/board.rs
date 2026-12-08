//! The computed values of a board's cards ([`BoardComputed`]): every computed property
//! of the plan, for every card, in the plan's order.

use std::collections::{BTreeMap, HashMap};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ComputedPlan, RollupSource, Step};
use crate::JsonMap;
use crate::board_ops::{DoneWhen, is_card_done};
use crate::card_property::{CardPropertyDefinition, CardPropertyError, PropertyType};
use crate::formula::{Clock, ComputedValue, DatePoint, FormulaFault, FormulaValue};

/// How many bytes of text a board's computed values hold together, at most: a text that
/// does not fit in what is left is [`FormulaFault::TextTooLong`], as one past
/// [`crate::formula::FORMULA_MAX_TEXT_CHARS`] is, so that ten thousand cards of a hundred
/// formulas of long texts do not fill the server's memory.
pub const COMPUTED_TEXT_BYTES: usize = 16 * 1024 * 1024;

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
/// properties and rule of done, its cards that are no templates, and the milliseconds
/// the reader alone logged on each of them in finished time entries (another's time
/// entries are theirs: no rollup shows them).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardSource {
    /// The board's card properties.
    pub definitions: Vec<CardPropertyDefinition>,
    /// The board's rule of done.
    pub done_when: Option<DoneWhen>,
    /// The cards, oldest first.
    pub cards: Vec<CardSource>,
    /// The reader's logged milliseconds by card identifier; a card not here has none.
    pub logged: HashMap<String, i64>,
}

/// What a board's computed values are made of.
#[derive(Debug, Clone, Copy)]
pub struct BoardCards<'b> {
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
        let cards: Vec<ComputedCard<'_>> = self.cards.iter().map(CardSource::as_computed).collect();
        Ok(plan.evaluate(&BoardCards {
            definitions: &self.definitions,
            done_when: self.done_when.as_ref(),
            cards: &cards,
            logged: &self.logged,
            clock,
        }))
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

    /// [`Self::values`], with texts of at most `text_bytes` bytes together, in the
    /// order they are computed.
    pub(super) fn values_within(
        &self,
        board: &BoardCards<'_>,
        text_bytes: usize,
    ) -> Vec<HashMap<String, FormulaValue>> {
        let mut left = text_bytes;
        let mut computed: Vec<HashMap<String, FormulaValue>> =
            vec![HashMap::new(); board.cards.len()];
        if self.steps.is_empty() {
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
        let read = |computed: &[HashMap<String, FormulaValue>], at: usize, id: &str| {
            if let Some(value) = computed[at].get(id) {
                return value.clone();
            }
            definitions
                .get(id)
                .map_or_default(|definition| stored_value(definition, &board.cards[at]))
        };
        for step in &self.steps {
            for at in 0..board.cards.len() {
                let value = match step {
                    Step::Formula { formula, .. } => {
                        let values: Vec<FormulaValue> = formula
                            .properties()
                            .iter()
                            .map(|id| read(&computed, at, id))
                            .collect();
                        formula.evaluate(&values, board.clock)
                    }
                    Step::Rollup { settings, .. } => {
                        let property = settings.property_id.as_deref();
                        match settings.source {
                            RollupSource::SubCards => {
                                let values: Vec<FormulaValue> = property.map_or_default(|id| {
                                    children[at]
                                        .iter()
                                        .map(|child| read(&computed, *child, id))
                                        .collect()
                                });
                                let done: Option<Vec<bool>> = board.done_when.map(|rule| {
                                    children[at]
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
                                    vec![FormulaValue::Empty; children[at].len()]
                                } else {
                                    values
                                };
                                settings.of_sub_cards(&sized, done.as_deref())
                            }
                            RollupSource::TimeEntries => {
                                let estimate =
                                    property.map_or_default(|id| read(&computed, at, id));
                                let logged = board.logged.get(board.cards[at].id).copied();
                                settings.of_time(logged, &estimate)
                            }
                        }
                    }
                };
                computed[at].insert(step.id().to_owned(), within(value, &mut left));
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

/// `value`, or [`FormulaFault::TextTooLong`] for a text longer than the `left` bytes of
/// the board's budget of texts, which a text that fits takes its bytes from.
fn within(value: FormulaValue, left: &mut usize) -> FormulaValue {
    let size = match &value {
        FormulaValue::Text(text) => text.len(),
        _ => 0,
    };
    if size > *left {
        return FormulaValue::Fault(FormulaFault::TextTooLong);
    }
    *left -= size;
    value
}

/// What a formula reads of a card's stored value of a property: the number a number
/// property's text begins with ([`leading_number`], finite), a checkbox's state, a date value's
/// first point (a whole day of a property whose deadlines end in UTC or Anywhere on
/// Earth as the moment it ends), the card's times, an option's label, the labels of options joined
/// by `, `, and texts as they are.
fn stored_value(definition: &CardPropertyDefinition, card: &ComputedCard<'_>) -> FormulaValue {
    let value = card.properties.get(&definition.id).unwrap_or(&Value::Null);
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

/// The first point of a date value: its day, or its moment.
fn date_point(value: &Value) -> Option<DatePoint> {
    let from = value.as_object()?.get("from")?;
    if let Some(day) = from.as_str() {
        return day.parse::<Date>().ok().map(DatePoint::Day);
    }
    from.as_i64().map(DatePoint::Instant)
}
