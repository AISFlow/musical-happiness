//! Cards that repeat: a card of a board that has a rule of done (`doneWhen`) and a due
//! date property may say how it repeats ([`Recurrence`]). When it is completed, the
//! server either makes the next card in the same write ([`RecurrenceMode::SpawnNext`],
//! the default) or advances the card's own due date and resets its completion state
//! ([`RecurrenceMode::AdvanceDue`]).
//!
//! In `spawn_next` mode, the next card carries the completed card's title, icon, parent
//! card, values and body, with the value of the rule of done set back to one that is not
//! done, the task items of the body unchecked, and the due date moved on
//! ([`Recurrence::next_due`]). How it repeats goes with it to the next card; the
//! completed one keeps the identifier of the next (`recurredTo`), which the server alone
//! writes. Setting how it repeats again (undoing the completion sends it back) clears
//! that link, so a card completed, reopened and completed again makes one next card.
//!
//! Counted from the due date, the next cards of one card are a chain whose steps are
//! all counted from the due date of its first card ([`Recurrence::from`]), so that a
//! chain from the 31st keeps the ends of months, and one from the 29th of February
//! comes back to it in a leap year. Weekly recurrences may additionally pin specific
//! weekdays ([`Recurrence::by_weekday`]), and any recurrence may stop after an end date
//! ([`Recurrence::until`]).

mod days;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board_ops::DoneWhen;
use crate::body::Body;
use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::date_value::{LAST_MILLISECOND, is_calendar_date};
use crate::settings::TimeZone;
use crate::{JsonMap, PropertyValue};
pub use days::{RecurrenceAnchor, RecurrenceUnit, RecurrenceWeekday};

/// The member of a card's fields that says how it repeats.
pub const RECURRENCE_FIELD: &str = "recurrence";

/// The member of a completed card's fields that names the card made after it.
pub const RECURRED_TO_FIELD: &str = "recurredTo";

/// The member of a completed card's fields that holds the number of the card made
/// after it (`Card.number` of the card [`RECURRED_TO_FIELD`] names), written with it.
pub const RECURRED_TO_NUMBER_FIELD: &str = "recurredToNumber";

/// The most periods one step of a repeat may span: a year of days.
pub const MOST_PERIODS: u16 = 365;

/// How a repeating card handles completion.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceMode {
    /// Leave the completed card as history and create the next cycle's card atomically.
    #[default]
    SpawnNext,
    /// Advance the same card's due date to the next cycle and reset its done state.
    AdvanceDue,
}

impl RecurrenceMode {
    /// Whether this mode is the default (`spawn_next`), omitted on serialization.
    #[must_use]
    pub const fn is_default(self) -> bool {
        matches!(self, Self::SpawnNext)
    }

    /// Wire representation (`"spawn_next"` or `"advance_due"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpawnNext => "spawn_next",
            Self::AdvanceDue => "advance_due",
        }
    }
}

/// Checks whether a recurrence mode is the default (`spawn_next`).
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature `skip_serializing_if` asks for"
)]
const fn is_default_mode(mode: &RecurrenceMode) -> bool {
    mode.is_default()
}

/// How a card repeats: every `every` days, weeks, months or years, counted from its due
/// date or from the day it was completed, optionally constrained to weekdays (`byWeekday`)
/// and an inclusive end date (`until`), and either spawning a new card (`spawn_next`) or
/// advancing the card's own due date (`advance_due`) on completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", try_from = "RecurrenceShape")]
pub struct Recurrence {
    /// How many units apart: from 1 to 365.
    #[schema(minimum = 1, maximum = 365)]
    pub every: u16,
    /// The unit.
    pub unit: RecurrenceUnit,
    /// What the next due date is counted from.
    pub anchor: RecurrenceAnchor,
    /// The due date of the first card of the chain this card is of, which every step
    /// of a recurrence counted from the due date is counted from: the server hands it
    /// to the next card, and takes it away when how the card repeats is changed or
    /// its due date is. None for the first card; a date after the card's due date
    /// counts for none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "date_text_of"
    )]
    #[schema(value_type = Option<String>, format = Date, nullable = false)]
    pub from: Option<Date>,
    /// Specific days of the week for a weekly recurrence (`unit == "week"`), kept in
    /// Monday-to-Sunday order without duplicates. Empty for any other unit or when the
    /// card keeps its original weekday.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_weekday: Vec<RecurrenceWeekday>,
    /// Optional inclusive calendar date (`YYYY-MM-DD`) after which no further occurrence
    /// is scheduled: completing the last occurrence ends the recurrence instead of
    /// spawning or advancing past `until`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "date_text_of"
    )]
    #[schema(value_type = Option<String>, format = Date, nullable = false)]
    pub until: Option<Date>,
    /// What happens when the card is completed: spawn the next card (`spawn_next`, the
    /// default) or advance the same card's due date and reset its completion state
    /// (`advance_due`).
    #[serde(default, skip_serializing_if = "is_default_mode")]
    pub mode: RecurrenceMode,
}

/// A [`Recurrence`] as JSON has it, before its invariants are checked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecurrenceShape {
    every: u16,
    unit: RecurrenceUnit,
    #[serde(default)]
    anchor: RecurrenceAnchor,
    #[serde(default)]
    from: Option<String>,
    // `null` is as good as left out for each optional member, as the input schema of
    // `save_card` (`mcp/tools.json`) lets a client send it.
    #[serde(default)]
    by_weekday: Option<Vec<RecurrenceWeekday>>,
    #[serde(default)]
    until: Option<String>,
    #[serde(default)]
    mode: Option<RecurrenceMode>,
}

/// Why JSON is no [`Recurrence`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRecurrence {
    /// `every` is out of its range.
    #[error("a card repeats every 1 to 365 days, weeks, months or years")]
    OutOfRange,
    /// `from` is no day of the calendar.
    #[error("a chain of cards that repeat counts from a calendar date, YYYY-MM-DD")]
    NotADate,
    /// `until` is no day of the calendar.
    #[error("a recurrence end date must be a calendar date, YYYY-MM-DD")]
    InvalidUntil,
    /// `until` precedes `from`.
    #[error("a recurrence end date cannot be before its chain start date")]
    UntilBeforeFrom,
    /// `byWeekday` was specified for a non-weekly unit.
    #[error("byWeekday is only allowed when repeating by week")]
    WeekdayNeedsWeekly,
    /// `byWeekday` contained the same day more than once.
    #[error("byWeekday cannot contain duplicate days")]
    DuplicateWeekday,
}

impl TryFrom<RecurrenceShape> for Recurrence {
    type Error = InvalidRecurrence;

    fn try_from(shape: RecurrenceShape) -> Result<Self, Self::Error> {
        if !(1..=MOST_PERIODS).contains(&shape.every) {
            return Err(InvalidRecurrence::OutOfRange);
        }
        let from = parse_opt_date(shape.from.as_deref(), InvalidRecurrence::NotADate)?;
        let until = parse_opt_date(shape.until.as_deref(), InvalidRecurrence::InvalidUntil)?;
        if let (Some(from_date), Some(until_date)) = (from, until)
            && until_date < from_date
        {
            return Err(InvalidRecurrence::UntilBeforeFrom);
        }
        let mut by_weekday = shape.by_weekday.unwrap_or_default();
        if !by_weekday.is_empty() && shape.unit != RecurrenceUnit::Week {
            return Err(InvalidRecurrence::WeekdayNeedsWeekly);
        }
        by_weekday.sort_unstable();
        if by_weekday.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(InvalidRecurrence::DuplicateWeekday);
        }
        Ok(Self {
            every: shape.every,
            unit: shape.unit,
            anchor: shape.anchor,
            from,
            by_weekday,
            until,
            mode: shape.mode.unwrap_or_default(),
        })
    }
}

fn parse_opt_date(
    raw: Option<&str>,
    error: InvalidRecurrence,
) -> Result<Option<Date>, InvalidRecurrence> {
    match raw {
        Some(text) if is_calendar_date(text) => text.parse().map(Some).map_err(|_| error),
        Some(_) => Err(error),
        None => Ok(None),
    }
}

/// Writes an optional calendar date as `YYYY-MM-DD`.
#[expect(
    clippy::ref_option,
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature `serialize_with` asks for"
)]
fn date_text_of<S: serde::Serializer>(date: &Option<Date>, out: S) -> Result<S::Ok, S::Error> {
    match date {
        Some(date) => out.collect_str(date),
        None => out.serialize_none(),
    }
}

impl Recurrence {
    /// How the card whose fields these are repeats; `None` for a card that does not, or
    /// whose member is no recurrence.
    #[must_use]
    pub fn of_fields(fields: &JsonMap) -> Option<Self> {
        Self::deserialize(fields.0.get(RECURRENCE_FIELD)?).ok()
    }

    /// The recurrence as a card's fields hold it.
    #[must_use]
    pub fn to_value(&self) -> PropertyValue {
        let mut value = json!({
            "every": self.every,
            "unit": self.unit,
            "anchor": self.anchor,
        });
        if let Some(from) = self.from {
            value["from"] = Value::from(from.to_string());
        }
        if !self.by_weekday.is_empty() {
            value["byWeekday"] = Value::Array(
                self.by_weekday
                    .iter()
                    .map(|day| Value::from(day.as_str()))
                    .collect(),
            );
        }
        if let Some(until) = self.until {
            value["until"] = Value::from(until.to_string());
        }
        if !self.mode.is_default() {
            value["mode"] = Value::from(self.mode.as_str());
        }
        PropertyValue(value)
    }

    /// Whether `other` repeats with the exact same rule, wherever its chain is counted from.
    #[must_use]
    pub fn same_rule(&self, other: &Self) -> bool {
        (
            self.every,
            self.unit,
            self.anchor,
            self.by_weekday.as_slice(),
            self.until,
            self.mode,
        ) == (
            other.every,
            other.unit,
            other.anchor,
            other.by_weekday.as_slice(),
            other.until,
            other.mode,
        )
    }

    /// Whether `other` keeps the same calendar cadence, even if `until` or `mode` changed.
    #[must_use]
    pub fn same_rhythm(&self, other: &Self) -> bool {
        (
            self.every,
            self.unit,
            self.anchor,
            self.by_weekday.as_slice(),
        ) == (
            other.every,
            other.unit,
            other.anchor,
            other.by_weekday.as_slice(),
        )
    }

    /// The same rule, as the first card of a chain has it.
    #[must_use]
    pub fn anew(&self) -> Self {
        Self {
            from: None,
            ..self.clone()
        }
    }

    /// How the next card repeats, after a card due `due` (in `time_zone`'s days):
    /// counted from the due date, from the first date of the chain, which is `due`'s
    /// own for the first card of one; counted from the day it is done, from nothing.
    #[must_use]
    pub fn handed_on(&self, due: Option<&PropertyValue>, time_zone: &TimeZone) -> Self {
        let from = match self.anchor {
            RecurrenceAnchor::Due => day_of(due, &zone_of(time_zone)).map(|old| self.origin(old)),
            RecurrenceAnchor::Done => None,
        };
        Self {
            from,
            ..self.clone()
        }
    }

    /// Whether a card due `due` (in `time_zone`'s days) is due on a date of the chain
    /// this recurrence counts from ([`Recurrence::from`]): its first date, or a whole
    /// number of steps after it. A due date moved onto its chain (the undo of a
    /// completion that advanced the card in place gives the date before back) keeps the
    /// chain; any other starts it anew. Never for a rule counted from the day it is
    /// done, whose chain is none.
    #[must_use]
    pub fn is_on_chain(&self, due: Option<&PropertyValue>, time_zone: &TimeZone) -> bool {
        let (Some(from), RecurrenceAnchor::Due) = (self.from, self.anchor) else {
            return false;
        };
        let Some(day) = day_of(due, &zone_of(time_zone)) else {
            return false;
        };
        day == from
            || (day > from
                && day
                    .yesterday()
                    .ok()
                    .and_then(|before| self.first_after(from, before))
                    == Some(day))
    }
}

/// The zone of the settings' time zone: UTC where they leave it to the device.
fn zone_of(time_zone: &TimeZone) -> jiff::tz::TimeZone {
    time_zone
        .name()
        .and_then(|name| jiff::tz::TimeZoneDatabase::bundled().get(name).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC)
}

/// The day a due value begins on in `zone`: its first date, or the day of its time.
fn day_of(due: Option<&PropertyValue>, zone: &jiff::tz::TimeZone) -> Option<Date> {
    let from = due.and_then(|v| v.0.as_object())?.get("from")?;
    if let Some(day) = from.as_str() {
        return day.parse().ok();
    }
    let millis = from.as_i64()?;
    Some(
        zone.to_datetime(Timestamp::from_millisecond(millis).ok()?)
            .date(),
    )
}

/// A date as a date value writes it, if it is one a date value may have.
fn date_text(date: Date) -> Option<String> {
    let text = date.to_string();
    is_calendar_date(&text).then_some(text)
}

/// A time as a date value writes it, if it is one a date value may have.
fn time_value(millis: i64) -> Option<i64> {
    (0..=LAST_MILLISECOND).contains(&millis).then_some(millis)
}

/// Whether `field` in `fields` is how a card repeats, as a card's fields hold it.
pub(crate) fn is_recurrence_field(fields: &JsonMap, field: &str) -> bool {
    matches!(fields.0.get(field), Some(v) if Recurrence::deserialize(v).is_ok())
}

/// Whether `field` in `fields` may name the card made after a completed one.
pub(crate) fn is_recurred_to_field(fields: &JsonMap, field: &str) -> bool {
    matches!(fields.0.get(field), Some(Value::String(s)) if crate::id::is_id(s))
}

/// Whether `field` in `fields` may be the number of the card made after a completed one:
/// a card number, from 1.
pub(crate) fn is_recurred_to_number_field(fields: &JsonMap, field: &str) -> bool {
    let number = fields.0.get(field).and_then(Value::as_u64);
    number.is_some_and(|n| n >= 1 && u32::try_from(n).is_ok())
}

/// The value of the property of the rule of done (`definition`) that the next card
/// starts with, not done, from the completed card's (`current`) and the one it had
/// before it was done (`before`): for a choice of one, the option it was in if that is
/// one of the property's and not done, else the first that is not done; for a choice
/// of several, what was chosen but the options that are done; for a checkbox, none.
/// `None` for no value.
#[must_use]
pub fn not_done_value(
    definition: &CardPropertyDefinition,
    done_when: &DoneWhen,
    current: Option<&PropertyValue>,
    before: Option<&PropertyValue>,
) -> Option<PropertyValue> {
    let is_done = |id: &str| done_when.option_ids.iter().any(|done| done == id);
    let open = |id: &str| !is_done(id) && definition.options.iter().any(|option| option.id == id);
    match definition.property_type {
        PropertyType::Select => before
            .and_then(|v| v.0.as_str())
            .filter(|id| open(id))
            .or_else(|| {
                definition
                    .options
                    .iter()
                    .map(|option| option.id.as_str())
                    .find(|id| !is_done(id))
            })
            .map(|id| PropertyValue(Value::from(id))),
        PropertyType::MultiSelect => {
            let kept: Vec<Value> = current
                .and_then(|v| v.0.as_array())
                .into_iter()
                .flatten()
                .filter(|item| item.as_str().is_some_and(|id| !is_done(id)))
                .cloned()
                .collect();
            (!kept.is_empty()).then_some(PropertyValue(Value::Array(kept)))
        }
        PropertyType::Checkbox => None,
        _ => current.cloned(),
    }
}

/// The body with every task item unchecked, for the next card of one that repeats.
#[must_use]
pub fn with_tasks_unchecked(body: &Body) -> Body {
    let mut document = body.document().clone();
    uncheck(&mut document.0);
    Body::from_stored(document)
}

fn uncheck(node: &mut Value) {
    let Value::Object(members) = node else {
        return;
    };
    if members.get("type").and_then(Value::as_str) == Some("taskItem")
        && let Some(Value::Object(attrs)) = members.get_mut("attrs")
        && attrs.contains_key("checked")
    {
        attrs.insert("checked".to_owned(), Value::Bool(false));
    }
    if let Some(Value::Array(content)) = members.get_mut("content") {
        content.iter_mut().for_each(uncheck);
    }
}

#[cfg(test)]
mod tests;
