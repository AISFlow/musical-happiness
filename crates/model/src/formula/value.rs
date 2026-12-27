//! What a formula or a rollup comes to ([`FormulaValue`]), and how it goes to the
//! client ([`ComputedValue`]).

use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use super::FORMULA_MAX_TEXT_CHARS;

/// Why a formula has no value for a card, though it is well-formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum FormulaFault {
    /// A number was divided by zero, or its remainder taken by zero.
    DivisionByZero,
    /// A number came out too large to be one (an overflow to infinity).
    NotFinite,
    /// A text came out longer than [`FORMULA_MAX_TEXT_CHARS`] characters.
    TextTooLong,
    /// `dateAdd` was given a unit that is none of `days`, `weeks` and `months`.
    InvalidUnit,
    /// A number was met where a date is taken, or a date where a number is: the least or
    /// the greatest of linked cards is either, by the property of theirs it reads, which
    /// is not known when the formula is stored.
    WrongType,
    /// A date came out before the year 1 or after the year 9999.
    DateOutOfRange,
    /// The cards of the board link more cards of other boards than its rollups gather
    /// (`LINKED_CARDS_MAX`), of which no part is shown as the whole.
    TooManyLinks,
}

/// A day or a moment, as a formula reads a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePoint {
    /// A day of the calendar, the same for everybody.
    Day(Date),
    /// A moment, in milliseconds since the Unix epoch.
    Instant(i64),
}

impl DatePoint {
    /// The day it is in `zone`: itself, or the day of the moment there.
    #[must_use]
    pub fn day_in(self, zone: &TimeZone) -> Option<Date> {
        match self {
            Self::Day(day) => Some(day),
            Self::Instant(millis) => jiff::Timestamp::from_millisecond(millis)
                .ok()
                .map(|at| zone.to_datetime(at).date()),
        }
    }
}

/// What a formula or a rollup comes to for one card.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum FormulaValue {
    /// Nothing: an empty property, or what is made of empty ones.
    #[default]
    Empty,
    /// A finite number.
    Number(f64),
    /// A text of at most [`FORMULA_MAX_TEXT_CHARS`] characters.
    Text(String),
    /// True or false.
    Bool(bool),
    /// A day or a moment.
    Date(DatePoint),
    /// Why there is no value.
    Fault(FormulaFault),
}

impl FormulaValue {
    /// A number, or [`FormulaFault::NotFinite`] for what is no finite one.
    #[must_use]
    pub fn number(number: f64) -> Self {
        if number.is_finite() {
            // `-0` reads as `0` to people.
            Self::Number(if number == 0.0 { 0.0 } else { number })
        } else {
            Self::Fault(FormulaFault::NotFinite)
        }
    }

    /// A text, or [`FormulaFault::TextTooLong`] past the cap.
    #[must_use]
    pub fn text(text: String) -> Self {
        if text.chars().count() > FORMULA_MAX_TEXT_CHARS {
            Self::Fault(FormulaFault::TextTooLong)
        } else {
            Self::Text(text)
        }
    }

    /// The number it is, or `None` of nothing.
    ///
    /// # Errors
    ///
    /// Returns the fault it is, and [`FormulaFault::WrongType`] for a value of another
    /// type.
    pub(crate) const fn as_number(&self) -> Result<Option<f64>, FormulaFault> {
        match self {
            Self::Number(number) => Ok(Some(*number)),
            Self::Empty => Ok(None),
            Self::Fault(fault) => Err(*fault),
            Self::Text(_) | Self::Bool(_) | Self::Date(_) => Err(FormulaFault::WrongType),
        }
    }

    /// The date it is, or `None` of nothing.
    ///
    /// # Errors
    ///
    /// As [`Self::as_number`].
    pub(crate) const fn as_date(&self) -> Result<Option<DatePoint>, FormulaFault> {
        match self {
            Self::Date(point) => Ok(Some(*point)),
            Self::Empty => Ok(None),
            Self::Fault(fault) => Err(*fault),
            Self::Text(_) | Self::Bool(_) | Self::Number(_) => Err(FormulaFault::WrongType),
        }
    }

    /// Whether it is nothing: [`Self::Empty`], or an empty text.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(text) => text.is_empty(),
            Self::Number(_) | Self::Bool(_) | Self::Date(_) | Self::Fault(_) => false,
        }
    }

    /// How it reads in a text (`concat`, a cell of a table): a number in its shortest
    /// form to ten decimals, a day as `YYYY-MM-DD`, a moment as `YYYY-MM-DD HH:MM UTC`,
    /// nothing as the empty text.
    ///
    /// A text is the same for every reader of the board, so a moment in it is written in
    /// UTC and says so; where a moment is shown as a date, the reader's clock shows it.
    #[must_use]
    pub fn to_text(&self) -> String {
        match self {
            Self::Empty | Self::Fault(_) => String::new(),
            Self::Number(number) => format_number(*number),
            Self::Text(text) => text.clone(),
            Self::Bool(flag) => flag.to_string(),
            Self::Date(DatePoint::Day(day)) => day.to_string(),
            Self::Date(DatePoint::Instant(millis)) => jiff::Timestamp::from_millisecond(*millis)
                .map_or_else(
                    |_| String::new(),
                    |at| at.strftime("%Y-%m-%d %H:%M UTC").to_string(),
                ),
        }
    }

    /// What goes to the client; `None` for nothing.
    #[must_use]
    pub fn to_computed(&self) -> Option<ComputedValue> {
        Some(match self {
            Self::Empty => return None,
            Self::Number(number) => ComputedValue::Number(*number),
            Self::Text(text) if text.is_empty() => return None,
            Self::Text(text) => ComputedValue::Text(text.clone()),
            Self::Bool(flag) => ComputedValue::Bool(*flag),
            Self::Date(DatePoint::Day(day)) => ComputedValue::Date(ComputedDate {
                from: DateMark::Day(day.to_string()),
            }),
            Self::Date(DatePoint::Instant(millis)) => ComputedValue::Date(ComputedDate {
                from: DateMark::Time(*millis),
            }),
            Self::Fault(fault) => ComputedValue::Error(*fault),
        })
    }
}

/// A number as a text: an integer without a point, anything else to at most ten
/// decimals without the zeros that end it.
#[must_use]
pub fn format_number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        return format!("{number:.0}");
    }
    let written = format!("{number:.10}");
    let trimmed = written.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// A computed value as the client reads it: `{"type": "number", "value": 42}`; a date
/// is a date value of its `from` alone (`{"type": "date", "value": {"from":
/// "2026-03-05"}}`), and a value that could not be computed tells why (`{"type":
/// "error", "value": "divisionByZero"}`). A card's property without one is left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum ComputedValue {
    /// A finite number.
    Number(f64),
    /// A non-empty text.
    Text(String),
    /// True or false.
    Bool(bool),
    /// A day or a moment, as a date value.
    Date(ComputedDate),
    /// Why there is no value.
    Error(FormulaFault),
}

/// A computed date, as a date value of one point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ComputedDate {
    /// The day (`YYYY-MM-DD`) or the moment (milliseconds since the Unix epoch).
    pub from: DateMark,
}

/// A day or a moment of a [`ComputedDate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum DateMark {
    /// A day, `YYYY-MM-DD`.
    Day(String),
    /// A moment, in milliseconds since the Unix epoch.
    Time(i64),
}
