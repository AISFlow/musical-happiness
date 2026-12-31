//! The dates of a task as a card keeps them: a day or an instant, alone or with the one it
//! runs to, read from what Todoist, `TickTick` and Microsoft To Do write.

use fvoci_model::{JsonMap, check_date_value};
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use serde_json::Value;

use super::super::ics_time::{parse_ics_date, resolve_iana_tz};

/// Parses task start/due date strings (with optional IANA/Windows `tz_hint` and `all_day`
/// flag) into a validated fvoci `Date` property [`JsonMap`].
pub(in super::super) fn build_task_date_value(
    start_raw: Option<&str>,
    due_raw: Option<&str>,
    tz_hint: Option<&str>,
    all_day: Option<bool>,
) -> Option<JsonMap> {
    let row_tz = tz_hint.and_then(resolve_iana_tz);
    let tz = row_tz.clone().unwrap_or(TimeZone::UTC);
    let primary = due_raw.map(str::trim).filter(|s| !s.is_empty());
    let secondary = start_raw.map(str::trim).filter(|s| !s.is_empty());
    let (first, second) = match (secondary, primary) {
        (Some(s), Some(d)) => (s, Some(d)),
        (None, Some(d)) | (Some(d), None) => (d, None),
        (None, None) => return None,
    };

    let kind = if all_day == Some(true) {
        DateKind::AllDayIn(row_tz.as_ref())
    } else {
        DateKind::Flexible
    };
    let mut first = parse_single_task_point(first, &tz, kind)?;
    let second = second.and_then(|d| parse_single_task_point(d, &tz, kind));
    // A day that an instant follows is where it begins in the task's zone.
    if let (TaskPoint::Day(day), Some(TaskPoint::Millis(_))) = (first, second)
        && let Ok(begins) = tz.to_timestamp(DateTime::from(day))
    {
        first = TaskPoint::Millis(begins.as_millisecond());
    }
    // A span is from the first to a later second of its kind. Anything else is the
    // second alone, or the first where there is no second.
    let (from, to) = match (first, second) {
        (TaskPoint::Day(d1), Some(TaskPoint::Day(d2))) if d2 > d1 => (first, second),
        (TaskPoint::Millis(m1), Some(TaskPoint::Millis(m2))) if m2 > m1 => (first, second),
        (_, Some(only)) | (only, None) => (only, None),
    };
    let mut map = JsonMap::new();
    map.insert("from".to_owned(), from.value());
    if let Some(to) = to {
        map.insert("to".to_owned(), to.value());
    }
    check_date_value(&map).ok()?;
    Some(map)
}

#[derive(Debug, Clone, Copy)]
enum TaskPoint {
    Day(Date),
    Millis(i64),
}

impl TaskPoint {
    /// The point as a date value holds it: a day as text, an instant as its milliseconds.
    fn value(self) -> Value {
        match self {
            Self::Day(day) => Value::String(day.to_string()),
            Self::Millis(millis) => Value::from(millis),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum DateKind<'zone> {
    Flexible,
    /// A day, not a time: in the time zone the row names, when it names one.
    AllDayIn(Option<&'zone TimeZone>),
}

fn parse_single_task_point(raw: &str, tz: &TimeZone, kind: DateKind<'_>) -> Option<TaskPoint> {
    let trimmed = raw.trim();
    if let DateKind::AllDayIn(row_tz) = kind {
        // An instant with its offset, as TickTick writes in UTC (`+0000`), is the start of
        // the day where the task is: its date there, not the date written before `T`.
        if let Some(zone) = row_tz
            && let Ok(ts) = normalize_offset_timestamp(trimmed).parse::<Timestamp>()
        {
            return Some(TaskPoint::Day(zone.to_datetime(ts).date()));
        }
        return parse_flexible_date(trimmed).map(TaskPoint::Day);
    }
    if !trimmed.contains(['T', 't', ':']) {
        return parse_flexible_date(trimmed).map(TaskPoint::Day);
    }
    if let Ok(ts) = normalize_offset_timestamp(trimmed).parse::<Timestamp>() {
        return Some(TaskPoint::Millis(ts.as_millisecond()));
    }
    let normalized = trimmed.replace(' ', "T");
    let core = normalized.trim_end_matches(['Z', 'z']);
    let dt: DateTime = core.parse().ok()?;
    if !(1..=9999).contains(&dt.year()) {
        return None;
    }
    let effective_tz = if normalized.ends_with(['Z', 'z']) {
        &TimeZone::UTC
    } else {
        tz
    };
    let ts = effective_tz.to_timestamp(dt).ok()?;
    Some(TaskPoint::Millis(ts.as_millisecond()))
}

fn normalize_offset_timestamp(raw: &str) -> String {
    let s = raw.trim().replace(' ', "T");
    // TickTick exports `+0000` / `+0900` without a colon before minutes; RFC 3339 requires `+09:00`.
    // `get`, not indexing: the last five bytes of non-ASCII text need not start on a char.
    let offset_at = s.len().saturating_sub(5);
    if s.len() >= 24
        && let Some(tail) = s.get(offset_at..)
        && let [b'+' | b'-', digits @ ..] = tail.as_bytes()
        && digits.iter().all(u8::is_ascii_digit)
    {
        let (head, minutes) = s.split_at(s.len() - 2);
        return format!("{head}:{minutes}");
    }
    s
}

/// Parses `YYYY-MM-DD`, `YYYY/MM/DD`, `YYYYMMDD`, or `MM/DD/YYYY` into a [`Date`].
pub(super) fn parse_flexible_date(raw: &str) -> Option<Date> {
    let head = raw.split(['T', 't', ' ']).next()?.trim();
    if let Some(d) = parse_ics_date(head) {
        return Some(d);
    }
    let [first, second, last] = head.split('/').collect::<Vec<_>>()[..] else {
        return None;
    };
    // The year is the part of four digits: first, or last after the month and the day.
    let (year, month, day) = match (first.len(), last.len()) {
        (4, _) => (first, second, last),
        (_, 4) => (last, first, second),
        _ => return None,
    };
    let year: i16 = year.parse().ok()?;
    (1..=9999)
        .contains(&year)
        .then(|| Date::new(year, month.parse().ok()?, day.parse().ok()?).ok())?
}

/// The day a task's date value begins on: its `from` day, or the UTC day of its instant.
pub(in super::super) fn start_day(date_value: Option<&JsonMap>) -> Option<Date> {
    match date_value?.0.get("from")? {
        Value::String(day) => day.parse::<Date>().ok(),
        Value::Number(millis) => {
            let instant = Timestamp::from_millisecond(millis.as_i64()?).ok()?;
            Some(instant.to_zoned_datetime(TimeZone::UTC).date())
        }
        _ => None,
    }
}
