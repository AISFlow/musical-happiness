//! The functions of a formula that make a text, a rounded number or a date of another:
//! nothing stays nothing, and a fault stays the fault it is.

use jiff::Span;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::FORMULA_MAX_TEXT_CHARS;
use super::value::{DatePoint, FormulaFault, FormulaValue};

/// What `change` makes of a number.
pub(super) fn of_number(value: FormulaValue, change: impl Fn(f64) -> f64) -> FormulaValue {
    match value {
        FormulaValue::Number(number) => FormulaValue::number(change(number)),
        other => other,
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
pub(super) fn date_add(
    date: FormulaValue,
    amount: &FormulaValue,
    unit: &FormulaValue,
    zone: &TimeZone,
) -> FormulaValue {
    for value in [&date, amount, unit] {
        if let FormulaValue::Fault(fault) = value {
            return FormulaValue::Fault(*fault);
        }
    }
    let (FormulaValue::Date(point), FormulaValue::Number(amount)) = (date, amount) else {
        return FormulaValue::Empty;
    };
    let span = match unit {
        FormulaValue::Text(unit) => match unit.as_str() {
            "days" => Span::new().try_days(whole(*amount)),
            "weeks" => Span::new().try_weeks(whole(*amount)),
            "months" => Span::new().try_months(whole(*amount)),
            _ => return FormulaValue::Fault(FormulaFault::InvalidUnit),
        },
        _ => return FormulaValue::Fault(FormulaFault::InvalidUnit),
    };
    span.ok().and_then(|span| later(point, span, zone)).map_or(
        FormulaValue::Fault(FormulaFault::DateOutOfRange),
        FormulaValue::Date,
    )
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
pub(super) fn format_date(date: FormulaValue, zone: &TimeZone) -> FormulaValue {
    match date {
        FormulaValue::Date(point) => point.day_in(zone).map_or(FormulaValue::Empty, |day| {
            FormulaValue::Text(day.to_string())
        }),
        other => other,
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
