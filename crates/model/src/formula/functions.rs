//! The functions of a formula that make a text, a rounded number or a date of another:
//! nothing stays nothing, a fault stays the fault it is, and what is not of the type a
//! function takes is [`FormulaFault::WrongType`].

use jiff::Span;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::FORMULA_MAX_TEXT_CHARS;
use super::value::{DatePoint, FormulaFault, FormulaValue};

/// What `change` makes of a number.
pub(super) fn of_number(value: &FormulaValue, change: impl Fn(f64) -> f64) -> FormulaValue {
    match value.as_number() {
        Ok(number) => number.map_or_default(|number| FormulaValue::number(change(number))),
        Err(fault) => FormulaValue::Fault(fault),
    }
}

/// What `change` makes of a text, which may come out longer than it was.
pub(super) fn of_text(value: FormulaValue, change: impl Fn(&str) -> String) -> FormulaValue {
    match value {
        FormulaValue::Text(text) => FormulaValue::text(change(&text)),
        other => other,
    }
}

/// `text` with every `from` in it made `to`: as it is where `from` is nothing, and
/// without `from` where `to` is nothing. It stops at the cap of a text while it is made,
/// so that what it holds is never more than that and one more part.
pub(super) fn replace(text: FormulaValue, from: &FormulaValue, to: &FormulaValue) -> FormulaValue {
    for value in [&text, from, to] {
        if let FormulaValue::Fault(fault) = value {
            return FormulaValue::Fault(*fault);
        }
    }
    let (FormulaValue::Text(whole), FormulaValue::Text(from)) = (&text, from) else {
        return text;
    };
    if from.is_empty() {
        return text;
    }
    let to = match to {
        FormulaValue::Text(to) => to.as_str(),
        _ => "",
    };
    let to_chars = to.chars().count();
    let mut made = String::with_capacity(whole.len());
    let mut chars = 0;
    for (index, part) in whole.split(from.as_str()).enumerate() {
        if index > 0 {
            made.push_str(to);
            chars += to_chars;
        }
        made.push_str(part);
        chars += part.chars().count();
        if chars > FORMULA_MAX_TEXT_CHARS {
            return FormulaValue::Fault(FormulaFault::TextTooLong);
        }
    }
    FormulaValue::Text(made)
}

/// The date `amount` `unit`s after `date`: a day stays a day, and a moment keeps its time
/// of day in `zone`. A part of a day, a week or a month is left out of the amount, and
/// the last day of a shorter month stands for one it has not.
///
/// # Errors
///
/// Returns the first fault among the arguments, and why there is no such date.
pub(super) fn date_add(
    date: &FormulaValue,
    amount: &FormulaValue,
    unit: &FormulaValue,
    zone: &TimeZone,
) -> Result<FormulaValue, FormulaFault> {
    let (point, amount) = (date.as_date()?, amount.as_number()?);
    if let FormulaValue::Fault(fault) = unit {
        return Err(*fault);
    }
    let (Some(point), Some(amount)) = (point, amount.map(whole)) else {
        return Ok(FormulaValue::Empty);
    };
    let span = match unit {
        FormulaValue::Text(unit) => match unit.as_str() {
            "days" => Span::new().try_days(amount),
            "weeks" => Span::new().try_weeks(amount),
            "months" => Span::new().try_months(amount),
            _ => return Err(FormulaFault::InvalidUnit),
        },
        _ => return Err(FormulaFault::InvalidUnit),
    };
    span.ok()
        .and_then(|span| later(point, span, zone))
        .map(FormulaValue::Date)
        .ok_or(FormulaFault::DateOutOfRange)
}

/// `point` moved by `span`; `None` where that is outside the years 1 to 9999.
fn later(point: DatePoint, span: Span, zone: &TimeZone) -> Option<DatePoint> {
    let in_range = |day: Date| day.year() >= 1;
    match point {
        DatePoint::Day(day) => {
            let day = day.checked_add(span).ok()?;
            in_range(day).then_some(DatePoint::Day(day))
        }
        DatePoint::Instant(millis) => {
            let moved = jiff::Timestamp::from_millisecond(millis)
                .ok()?
                .to_zoned_datetime(zone.clone())
                .checked_add(span)
                .ok()?;
            in_range(moved.date()).then(|| DatePoint::Instant(moved.timestamp().as_millisecond()))
        }
    }
}

/// The day of `date` in `zone`, as `YYYY-MM-DD`.
pub(super) fn format_date(date: &FormulaValue, zone: &TimeZone) -> FormulaValue {
    match date.as_date() {
        Ok(point) => point
            .and_then(|point| point.day_in(zone))
            .map_or_default(|day| FormulaValue::Text(day.to_string())),
        Err(fault) => FormulaValue::Fault(fault),
    }
}

/// The whole part of an amount. One past what an integer holds becomes the last it
/// holds, which is past every date.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a float becomes an integer by dropping its fraction and stopping at the ends"
)]
fn whole(amount: f64) -> i64 {
    amount as i64
}
