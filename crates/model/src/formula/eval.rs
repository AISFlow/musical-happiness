//! What a checked formula comes to for one card: the tree is walked once, each node
//! once, so the work is bounded by its [`super::FORMULA_MAX_NODES`] nodes, and the
//! recursion by its depth.

use std::cmp::Ordering;

use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::Function;
use super::functions;
use super::parse::{Compare, Node, NodeKind, Sign, Times};
use super::value::{DatePoint, FormulaFault, FormulaValue};

/// The most decimals `round` keeps.
const ROUND_MAX_DIGITS: i32 = 10;

/// Which end of an order is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// The least.
    Least,
    /// The greatest.
    Greatest,
}

impl Bound {
    /// Whether `order`, of a candidate against the best so far, makes it the better.
    pub(crate) fn prefers(self, order: Ordering) -> bool {
        match self {
            Self::Least => order == Ordering::Less,
            Self::Greatest => order == Ordering::Greater,
        }
    }
}

/// How the operands of a logical operator are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// `and`: all are true.
    All,
    /// `or`: any is true.
    Any,
}

/// What a formula is evaluated with: the values of the properties it names, by their
/// place among its references, and the clock and the time zone of its reader.
#[derive(Debug, Clone, Copy)]
pub struct Clock<'z> {
    /// Now, in milliseconds since the Unix epoch.
    pub now: i64,
    /// The time zone the reader's days are in: what days count in, and the day
    /// `formatDate` writes. A moment joined to a text as it is (`concat`) is never
    /// written in it ([`FormulaValue::to_text`]).
    pub zone: &'z TimeZone,
}

impl Clock<'_> {
    /// The reader's day now.
    fn today(&self) -> Option<Date> {
        DatePoint::Instant(self.now).day_in(self.zone)
    }
}

pub(super) fn evaluate(node: &Node, values: &[FormulaValue], clock: Clock<'_>) -> FormulaValue {
    let eval = |child: &Node| evaluate(child, values, clock);
    match &node.kind {
        NodeKind::Number(number) => FormulaValue::number(*number),
        NodeKind::Text(text) => FormulaValue::text(text.clone()),
        NodeKind::Bool(flag) => FormulaValue::Bool(*flag),
        NodeKind::Property(index) => values.get(*index).cloned().unwrap_or_default(),
        NodeKind::Negate(operand) => match eval(operand) {
            FormulaValue::Number(number) => FormulaValue::number(-number),
            other => other,
        },
        NodeKind::Not(operand) => match eval(operand) {
            FormulaValue::Fault(fault) => FormulaValue::Fault(fault),
            other => FormulaValue::Bool(!truthy(&other)),
        },
        NodeKind::Sum(first, rest) => {
            let operands = rest.iter().map(|(sign, node)| (*sign, eval(node)));
            sum(eval(first), operands)
        }
        NodeKind::Product(first, rest) => {
            let operands = rest.iter().map(|(times, node)| (*times, eval(node)));
            product(&eval(first), operands)
        }
        NodeKind::Compare(operator, left, right) => compare(*operator, &eval(left), &eval(right)),
        NodeKind::And(operands) => logic(operands.iter().map(eval), Join::All),
        NodeKind::Or(operands) => logic(operands.iter().map(eval), Join::Any),
        NodeKind::Call(function, arguments) => call(*function, arguments, values, clock),
    }
}

/// Whether a value counts as true in `if`, `and`, `or` and `not`: nothing is false.
fn truthy(value: &FormulaValue) -> bool {
    match value {
        FormulaValue::Bool(flag) => *flag,
        FormulaValue::Number(number) => *number != 0.0,
        FormulaValue::Text(text) => !text.is_empty(),
        FormulaValue::Date(_) => true,
        FormulaValue::Empty | FormulaValue::Fault(_) => false,
    }
}

/// The number of an operand of arithmetic: nothing counts as zero, beside a number, and
/// what is no number is a fault rather than nothing.
fn operand(value: &FormulaValue) -> Result<Option<f64>, FormulaFault> {
    match value {
        FormulaValue::Number(number) => Ok(Some(*number)),
        FormulaValue::Fault(fault) => Err(*fault),
        FormulaValue::Empty => Ok(None),
        FormulaValue::Text(_) | FormulaValue::Bool(_) | FormulaValue::Date(_) => {
            Err(FormulaFault::WrongType)
        }
    }
}

fn sum(first: FormulaValue, mut rest: impl Iterator<Item = (Sign, FormulaValue)>) -> FormulaValue {
    let mut seen = false;
    let mut total = 0.0;
    let mut add = |sign: Sign, value: FormulaValue| -> Result<(), FormulaFault> {
        if let Some(number) = operand(&value)? {
            seen = true;
            total += if sign == Sign::Plus { number } else { -number };
        }
        Ok(())
    };
    let added = add(Sign::Plus, first).and_then(|()| rest.try_for_each(|(s, v)| add(s, v)));
    match added {
        Err(fault) => FormulaValue::Fault(fault),
        Ok(()) if seen => FormulaValue::number(total),
        Ok(()) => FormulaValue::Empty,
    }
}

/// A product: nothing as a factor or a divisor makes nothing, unlike a sum's operand,
/// since a product of an unknown is unknown.
fn product(
    first: &FormulaValue,
    rest: impl Iterator<Item = (Times, FormulaValue)>,
) -> FormulaValue {
    let mut empty = false;
    let mut total = match operand(first) {
        Err(fault) => return FormulaValue::Fault(fault),
        Ok(Some(number)) => number,
        Ok(None) => {
            empty = true;
            0.0
        }
    };
    for (times, value) in rest {
        let number = match operand(&value) {
            Err(fault) => return FormulaValue::Fault(fault),
            Ok(Some(number)) => number,
            Ok(None) => {
                empty = true;
                continue;
            }
        };
        total = match times {
            Times::Multiply => total * number,
            Times::Divide | Times::Remainder if number == 0.0 => {
                return FormulaValue::Fault(FormulaFault::DivisionByZero);
            }
            Times::Divide => total / number,
            Times::Remainder => total % number,
        };
        if !empty && !total.is_finite() {
            return FormulaValue::Fault(FormulaFault::NotFinite);
        }
    }
    if empty {
        FormulaValue::Empty
    } else {
        FormulaValue::number(total)
    }
}

fn compare(operator: Compare, left: &FormulaValue, right: &FormulaValue) -> FormulaValue {
    if let FormulaValue::Fault(fault) = left {
        return FormulaValue::Fault(*fault);
    }
    if let FormulaValue::Fault(fault) = right {
        return FormulaValue::Fault(*fault);
    }
    if left.is_empty() || right.is_empty() {
        let both = left.is_empty() && right.is_empty();
        return match operator {
            Compare::Equal => FormulaValue::Bool(both),
            Compare::NotEqual => FormulaValue::Bool(!both),
            _ => FormulaValue::Empty,
        };
    }
    let order = match (left, right) {
        (FormulaValue::Number(a), FormulaValue::Number(b)) => a.partial_cmp(b),
        (FormulaValue::Text(a), FormulaValue::Text(b)) => Some(a.cmp(b)),
        (FormulaValue::Bool(a), FormulaValue::Bool(b)) => Some(a.cmp(b)),
        (FormulaValue::Date(a), FormulaValue::Date(b)) => Some(date_order(*a, *b)),
        _ => None,
    };
    let Some(order) = order else {
        return FormulaValue::Empty;
    };
    FormulaValue::Bool(match operator {
        Compare::Equal => order == Ordering::Equal,
        Compare::NotEqual => order != Ordering::Equal,
        Compare::Less => order == Ordering::Less,
        Compare::LessOrEqual => order != Ordering::Greater,
        Compare::Greater => order == Ordering::Greater,
        Compare::GreaterOrEqual => order != Ordering::Less,
    })
}

/// How two dates are ordered: days as days, moments as moments, and a day against a
/// moment by the moment the day begins in UTC.
fn date_order(a: DatePoint, b: DatePoint) -> Ordering {
    let millis = |point: DatePoint| match point {
        DatePoint::Instant(millis) => millis,
        DatePoint::Day(day) => day_start_millis(day),
    };
    match (a, b) {
        (DatePoint::Day(a), DatePoint::Day(b)) => a.cmp(&b),
        _ => millis(a).cmp(&millis(b)),
    }
}

/// The moment a day begins in UTC, in milliseconds since the Unix epoch.
pub(crate) fn day_start_millis(day: Date) -> i64 {
    jiff::tz::Offset::UTC
        .to_timestamp(day.to_datetime(jiff::civil::Time::midnight()))
        // Every day of the civil calendar is a moment in UTC.
        .map_or(0, jiff::Timestamp::as_millisecond)
}

/// `and` or `or` of the operands, short-circuiting as soon as the outcome is decided.
fn logic(operands: impl Iterator<Item = FormulaValue>, join: Join) -> FormulaValue {
    for value in operands {
        if let FormulaValue::Fault(fault) = value {
            return FormulaValue::Fault(fault);
        }
        match join {
            Join::All if !truthy(&value) => return FormulaValue::Bool(false),
            Join::Any if truthy(&value) => return FormulaValue::Bool(true),
            Join::All | Join::Any => {}
        }
    }
    FormulaValue::Bool(join == Join::All)
}

fn call(
    function: Function,
    arguments: &[Node],
    values: &[FormulaValue],
    clock: Clock<'_>,
) -> FormulaValue {
    let eval = |index: usize| {
        arguments
            .get(index)
            .map_or_default(|node| evaluate(node, values, clock))
    };
    match function {
        Function::If => match eval(0) {
            FormulaValue::Fault(fault) => FormulaValue::Fault(fault),
            condition if truthy(&condition) => eval(1),
            _ => eval(2),
        },
        Function::Round => round(&eval(0), arguments.get(1).map(|_| eval(1)).as_ref()),
        Function::Abs => functions::of_number(eval(0), f64::abs),
        Function::Min => extreme(Bound::Least, (0..arguments.len()).map(eval)),
        Function::Max => extreme(Bound::Greatest, (0..arguments.len()).map(eval)),
        Function::Concat => {
            let mut text = String::new();
            for value in (0..arguments.len()).map(eval) {
                if let FormulaValue::Fault(fault) = value {
                    return FormulaValue::Fault(fault);
                }
                text.push_str(&value.to_text());
                if text.len() > 4 * super::FORMULA_MAX_TEXT_CHARS {
                    return FormulaValue::Fault(FormulaFault::TextTooLong);
                }
            }
            FormulaValue::text(text)
        }
        Function::Len => match eval(0) {
            FormulaValue::Fault(fault) => FormulaValue::Fault(fault),
            FormulaValue::Text(text) => FormulaValue::number(count_as_number(&text)),
            _ => FormulaValue::Number(0.0),
        },
        Function::Contains => match (eval(0), eval(1)) {
            (FormulaValue::Fault(fault), _) | (_, FormulaValue::Fault(fault)) => {
                FormulaValue::Fault(fault)
            }
            (FormulaValue::Text(text), FormulaValue::Text(part)) => {
                FormulaValue::Bool(text.contains(part.as_str()))
            }
            (_, part) => FormulaValue::Bool(part.is_empty()),
        },
        Function::DaysBetween => days_between(&eval(0), &eval(1), clock.zone),
        Function::DaysUntil => match clock.today() {
            Some(today) => days_between(
                &FormulaValue::Date(DatePoint::Day(today)),
                &eval(0),
                clock.zone,
            ),
            None => FormulaValue::Empty,
        },
        Function::IsOverdue => match eval(0) {
            FormulaValue::Fault(fault) => FormulaValue::Fault(fault),
            FormulaValue::Date(DatePoint::Instant(millis)) => {
                FormulaValue::Bool(millis < clock.now)
            }
            FormulaValue::Date(DatePoint::Day(day)) => {
                FormulaValue::Bool(clock.today().is_some_and(|today| day < today))
            }
            _ => FormulaValue::Bool(false),
        },
        Function::Empty => match eval(0) {
            FormulaValue::Fault(fault) => FormulaValue::Fault(fault),
            value => FormulaValue::Bool(value.is_empty()),
        },
        Function::Coalesce => match eval(0) {
            value if value.is_empty() => eval(1),
            value => value,
        },
        Function::Floor => functions::of_number(eval(0), f64::floor),
        Function::Ceil => functions::of_number(eval(0), f64::ceil),
        Function::Lower => functions::of_text(eval(0), str::to_lowercase),
        Function::Upper => functions::of_text(eval(0), str::to_uppercase),
        Function::Trim => functions::of_text(eval(0), |text| text.trim().to_owned()),
        Function::Replace => functions::replace(eval(0), &eval(1), &eval(2)),
        Function::DateAdd => functions::date_add(eval(0), &eval(1), &eval(2), clock.zone),
        Function::FormatDate => functions::format_date(eval(0), clock.zone),
    }
}

/// The characters of a text, as a number: a text holds at most
/// [`super::FORMULA_MAX_TEXT_CHARS`] of them, which a float holds exactly.
fn count_as_number(text: &str) -> f64 {
    f64::from(u32::try_from(text.chars().count()).unwrap_or(u32::MAX))
}

fn round(value: &FormulaValue, digits: Option<&FormulaValue>) -> FormulaValue {
    let FormulaValue::Number(number) = value else {
        return value.clone();
    };
    let digits = match digits {
        // The most whole decimals up to the number asked for, at most ten.
        Some(FormulaValue::Number(digits)) => (0..=ROUND_MAX_DIGITS)
            .take_while(|kept| f64::from(*kept) <= *digits)
            .last()
            .unwrap_or(0),
        Some(FormulaValue::Fault(fault)) => return FormulaValue::Fault(*fault),
        _ => 0,
    };
    if number.fract() == 0.0 {
        return FormulaValue::number(*number);
    }
    let scale = 10_f64.powi(digits);
    FormulaValue::number((number * scale).round() / scale)
}

/// The least or the greatest of the operands that are something: numbers with
/// numbers, dates with dates.
fn extreme(bound: Bound, operands: impl Iterator<Item = FormulaValue>) -> FormulaValue {
    let mut best = FormulaValue::Empty;
    for value in operands {
        let better = match (&value, &best) {
            (FormulaValue::Fault(_), _) => return value,
            (_, FormulaValue::Empty) => !value.is_empty(),
            (FormulaValue::Number(a), FormulaValue::Number(b)) => {
                a.partial_cmp(b).is_some_and(|order| bound.prefers(order))
            }
            (FormulaValue::Date(a), FormulaValue::Date(b)) => bound.prefers(date_order(*a, *b)),
            _ => false,
        };
        if better {
            best = value;
        }
    }
    best
}

/// The days from the day of `from` to the day of `to`, each in `zone`: negative when
/// `to` is before.
fn days_between(from: &FormulaValue, to: &FormulaValue, zone: &TimeZone) -> FormulaValue {
    let day = |value: &FormulaValue| match value {
        FormulaValue::Date(point) => Ok(point.day_in(zone)),
        FormulaValue::Fault(fault) => Err(*fault),
        _ => Ok(None),
    };
    match (day(from), day(to)) {
        (Err(fault), _) | (_, Err(fault)) => FormulaValue::Fault(fault),
        (Ok(Some(from)), Ok(Some(to))) => match from.until(to) {
            Ok(span) => FormulaValue::number(f64::from(span.get_days())),
            Err(_) => FormulaValue::Empty,
        },
        _ => FormulaValue::Empty,
    }
}
