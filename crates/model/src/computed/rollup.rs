//! What a rollup gathers ([`RollupSettings`]): of a card's sub-cards, or of the time its
//! reader logged on it.

use serde::{Deserialize, Serialize};

use crate::formula::{Bound, DatePoint, FormulaType, FormulaValue, day_start_millis};

/// What a rollup's property is read as, where the plan finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RollupRead {
    /// It names none.
    Nothing,
    /// It names one that is not there, or one a rollup does not read.
    Unreadable,
    /// It names one read as this type.
    Of(FormulaType),
}

/// Where a rollup gathers from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum RollupSource {
    /// The card's sub-cards: those whose parent it is, one level down.
    SubCards,
    /// The time entries logged on the card by whoever reads it: an entry is its user's
    /// alone, so each reader is told of their own.
    TimeEntries,
}

/// What a rollup comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum RollupAggregate {
    /// Of sub-cards: how many there are.
    Count,
    /// Of sub-cards: the share of them done by the board's rule (`doneWhen`), in percent.
    CompletedPercent,
    /// Of sub-cards: the sum of a number property.
    Sum,
    /// Of sub-cards: the mean of a number property, of those that have one.
    Average,
    /// Of sub-cards: the least of a number or date property.
    Min,
    /// Of sub-cards: the greatest of a number or date property.
    Max,
    /// Of time entries: the hours logged.
    LoggedHours,
    /// Of time entries: the hours of the estimate (a number property) not yet logged;
    /// negative past it.
    RemainingHours,
    /// Of time entries: the hours logged past the estimate; negative under it.
    VarianceHours,
}

/// What a `rollup` property gathers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollupSettings {
    /// Where it gathers from.
    pub source: RollupSource,
    /// What it comes to: `count`, `completedPercent`, `sum`, `average`, `min` and `max`
    /// of sub-cards; `loggedHours`, `remainingHours` and `varianceHours` of time entries.
    pub aggregate: RollupAggregate,
    /// The property it reads, by identifier: of the sub-cards for `sum`, `average`
    /// (a number), `min` and `max` (a number or a date); the card's estimate in hours for
    /// `remainingHours` and `varianceHours` (a number). Left out for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub property_id: Option<String>,
}

/// Milliseconds in an hour.
const HOUR_MILLIS: f64 = 3_600_000.0;

impl RollupSettings {
    /// The type the rollup comes to, given the type its property is read as (`None`
    /// outside: no property; `Some(None)`: one that is not there or no formula reads).
    ///
    /// # Errors
    ///
    /// Returns what is wrong in English words: an aggregate of another source, a property
    /// asked for and not given or given and not asked for, or of a type it does not
    /// gather.
    pub(crate) fn value_type(&self, read: RollupRead) -> Result<FormulaType, &'static str> {
        use RollupAggregate as A;
        let of_sub_cards = matches!(
            self.aggregate,
            A::Count | A::CompletedPercent | A::Sum | A::Average | A::Min | A::Max
        );
        if of_sub_cards != (self.source == RollupSource::SubCards) {
            return Err("the aggregate is not one of its source");
        }
        let wants_property = !matches!(
            self.aggregate,
            A::Count | A::CompletedPercent | A::LoggedHours
        );
        match (wants_property, read) {
            (false, RollupRead::Nothing) => Ok(FormulaType::Number),
            (false, _) => Err("the aggregate reads no property: leave propertyId out"),
            (true, RollupRead::Nothing) => {
                Err("the aggregate reads a property: give its propertyId")
            }
            (true, RollupRead::Unreadable) => Err("propertyId names no property a rollup reads"),
            (true, RollupRead::Of(found)) => match (self.aggregate, found) {
                (A::Min | A::Max, FormulaType::Number | FormulaType::Date) => Ok(found),
                (A::Min | A::Max, _) => Err("min and max read a number or a date property"),
                (_, FormulaType::Number) => Ok(FormulaType::Number),
                _ => Err("the aggregate reads a number property"),
            },
        }
    }

    /// What it comes to of sub-cards, given the value of its property on each and
    /// whether each is done (`None` where the board has no rule of done).
    pub(crate) fn of_sub_cards(
        &self,
        values: &[FormulaValue],
        done: Option<&[bool]>,
    ) -> FormulaValue {
        use RollupAggregate as A;
        let count = values.len().max(done.map_or(0, <[bool]>::len));
        match self.aggregate {
            A::Count => FormulaValue::number(as_float(count)),
            A::CompletedPercent => match done {
                Some(done) if !done.is_empty() => {
                    let finished = done.iter().filter(|done| **done).count();
                    FormulaValue::number(100.0 * as_float(finished) / as_float(done.len()))
                }
                _ => FormulaValue::Empty,
            },
            A::Sum | A::Average => {
                let numbers: Vec<f64> = values
                    .iter()
                    .filter_map(|value| match value {
                        FormulaValue::Number(number) => Some(*number),
                        _ => None,
                    })
                    .collect();
                if let Some(fault) = values.iter().find_map(fault_of) {
                    return FormulaValue::Fault(fault);
                }
                if numbers.is_empty() {
                    return FormulaValue::Empty;
                }
                let total: f64 = numbers.iter().sum();
                if self.aggregate == A::Sum {
                    FormulaValue::number(total)
                } else {
                    FormulaValue::number(total / as_float(numbers.len()))
                }
            }
            A::Min => extreme(Bound::Least, values),
            A::Max => extreme(Bound::Greatest, values),
            A::LoggedHours | A::RemainingHours | A::VarianceHours => FormulaValue::Empty,
        }
    }

    /// What it comes to of time entries, given the milliseconds the reader logged on
    /// the card (`None` for none) and the card's estimate.
    pub(crate) fn of_time(&self, logged: Option<i64>, estimate: &FormulaValue) -> FormulaValue {
        use RollupAggregate as A;
        let hours = logged.map(|millis| millis_as_float(millis) / HOUR_MILLIS);
        match self.aggregate {
            A::LoggedHours => hours.map_or(FormulaValue::Empty, FormulaValue::number),
            A::RemainingHours | A::VarianceHours => {
                let FormulaValue::Number(estimate) = estimate else {
                    return match estimate {
                        FormulaValue::Fault(fault) => FormulaValue::Fault(*fault),
                        _ => FormulaValue::Empty,
                    };
                };
                let logged = hours.unwrap_or(0.0);
                if self.aggregate == A::RemainingHours {
                    FormulaValue::number(estimate - logged)
                } else {
                    FormulaValue::number(logged - estimate)
                }
            }
            _ => FormulaValue::Empty,
        }
    }
}

fn fault_of(value: &FormulaValue) -> Option<crate::formula::FormulaFault> {
    match value {
        FormulaValue::Fault(fault) => Some(*fault),
        _ => None,
    }
}

/// The least or greatest number or date among `values`.
fn extreme(bound: Bound, values: &[FormulaValue]) -> FormulaValue {
    if let Some(fault) = values.iter().find_map(fault_of) {
        return FormulaValue::Fault(fault);
    }
    let numbers = values.iter().filter_map(|value| match value {
        FormulaValue::Number(number) => Some(*number),
        _ => None,
    });
    let picked = match bound {
        Bound::Least => numbers.reduce(f64::min),
        Bound::Greatest => numbers.reduce(f64::max),
    };
    if let Some(number) = picked {
        return FormulaValue::number(number);
    }
    let dates = values.iter().filter_map(|value| match value {
        FormulaValue::Date(point) => Some(*point),
        _ => None,
    });
    let picked = match bound {
        Bound::Least => dates.min_by_key(|point| sort_key(*point)),
        Bound::Greatest => dates.max_by_key(|point| sort_key(*point)),
    };
    picked.map_or(FormulaValue::Empty, FormulaValue::Date)
}

/// What a date sorts by: a day by the moment it begins in UTC, a moment as it is.
fn sort_key(point: DatePoint) -> i64 {
    match point {
        DatePoint::Instant(millis) => millis,
        DatePoint::Day(day) => day_start_millis(day),
    }
}

/// A count as a float: a board has at most `CARDS_PER_BOARD` cards, which a float
/// holds exactly.
fn as_float(count: usize) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Milliseconds as a float; logged time is far within the 2^53 a float holds exactly.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a sum of logged milliseconds is far below 2^53, which a float holds exactly"
)]
fn millis_as_float(millis: i64) -> f64 {
    millis as f64
}
