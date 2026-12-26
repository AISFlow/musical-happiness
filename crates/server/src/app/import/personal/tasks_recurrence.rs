//! Natural-language, RRULE, and structured JSON recurrence + date-time parsing for
//! Todoist, `TickTick`, and Microsoft To Do imports.

use fvoci_model::{
    JsonMap, MOST_PERIODS, Recurrence, RecurrenceAnchor, RecurrenceMode, RecurrenceUnit,
    RecurrenceWeekday, check_date_value,
};
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::Value;

use super::TaskPriority;
use super::ics_rrule::{count_until, parse_rrule};
use super::ics_time::{parse_ics_date, resolve_iana_tz};
use super::tasks_wire::{Kept, Loose, Shape};

/// Parses task start/due date strings (with optional IANA/Windows `tz_hint` and `all_day`
/// flag) into a validated fvoci `Date` property [`JsonMap`].
pub(super) fn build_task_date_value(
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
    let first_parsed = parse_single_task_point(first, &tz, kind)?;
    let second_parsed = second.and_then(|d| parse_single_task_point(d, &tz, kind));

    let mut map = JsonMap::new();
    match (first_parsed, second_parsed) {
        (TaskPoint::Day(d1), Some(TaskPoint::Day(d2))) if d2 > d1 => {
            map.insert("from".to_owned(), Value::String(d1.to_string()));
            map.insert("to".to_owned(), Value::String(d2.to_string()));
        }
        (_, Some(TaskPoint::Day(d2))) => {
            map.insert("from".to_owned(), Value::String(d2.to_string()));
        }
        (TaskPoint::Day(d1), None) => {
            map.insert("from".to_owned(), Value::String(d1.to_string()));
        }
        (TaskPoint::Millis(m1), Some(TaskPoint::Millis(m2))) if m2 > m1 => {
            map.insert("from".to_owned(), Value::from(m1));
            map.insert("to".to_owned(), Value::from(m2));
        }
        (TaskPoint::Day(d1), Some(TaskPoint::Millis(m2))) => {
            let m1 = tz
                .to_timestamp(DateTime::from(d1))
                .ok()
                .map(Timestamp::as_millisecond);
            if let Some(start_ms) = m1
                && m2 > start_ms
            {
                map.insert("from".to_owned(), Value::from(start_ms));
                map.insert("to".to_owned(), Value::from(m2));
            } else {
                map.insert("from".to_owned(), Value::from(m2));
            }
        }
        (_, Some(TaskPoint::Millis(m2))) => {
            map.insert("from".to_owned(), Value::from(m2));
        }
        (TaskPoint::Millis(m1), None) => {
            map.insert("from".to_owned(), Value::from(m1));
        }
    }
    check_date_value(&map).ok()?;
    Some(map)
}

#[derive(Debug, Clone, Copy)]
enum TaskPoint {
    Day(Date),
    Millis(i64),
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
    let parts: Vec<&str> = head.split('/').collect();
    if parts.len() == 3 {
        if parts[0].len() == 4 {
            let y: i16 = parts[0].parse().ok()?;
            let m: i8 = parts[1].parse().ok()?;
            let d: i8 = parts[2].parse().ok()?;
            return (1..=9999).contains(&y).then(|| Date::new(y, m, d).ok())?;
        }
        if parts[2].len() == 4 {
            let m: i8 = parts[0].parse().ok()?;
            let d: i8 = parts[1].parse().ok()?;
            let y: i16 = parts[2].parse().ok()?;
            return (1..=9999).contains(&y).then(|| Date::new(y, m, d).ok())?;
        }
    }
    None
}

/// Parses the repeat rule of a task that begins on `start`: an `RRULE` (its `COUNT`
/// counted from `start`) or a Todoist phrase. What of it a card cannot keep is answered
/// beside it, to be said.
pub(crate) fn parse_task_recurrence(
    raw: &str,
    start: Option<Date>,
) -> (Option<Recurrence>, Option<String>) {
    let trimmed = raw.trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("RRULE:") || upper.contains("FREQ=") {
        return parse_rrule(trimmed, &TimeZone::UTC, start);
    }
    (parse_task_recurrence_str(trimmed), None)
}

/// The day a task's date value begins on: its `from` day, or the UTC day of its instant.
pub(super) fn start_day(date_value: Option<&JsonMap>) -> Option<Date> {
    match date_value?.0.get("from")? {
        Value::String(day) => day.parse::<Date>().ok(),
        Value::Number(millis) => {
            let instant = Timestamp::from_millisecond(millis.as_i64()?).ok()?;
            Some(instant.to_zoned_datetime(TimeZone::UTC).date())
        }
        _ => None,
    }
}

/// Parses a Todoist / `TickTick` / MS To Do recurring string or `RRULE:...` into a [`Recurrence`].
pub(crate) fn parse_task_recurrence_str(raw: &str) -> Option<Recurrence> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("RRULE:") || upper.contains("FREQ=") {
        return parse_rrule(trimmed, &TimeZone::UTC, None).0;
    }
    let lower = trimmed.to_lowercase();
    let (anchor, body) = if let Some(rest) = lower.strip_prefix("every!") {
        (RecurrenceAnchor::Done, rest.trim())
    } else if let Some(rest) = lower.strip_prefix("after ") {
        (RecurrenceAnchor::Done, rest.trim())
    } else if let Some(rest) = lower.strip_prefix("every ") {
        (RecurrenceAnchor::Due, rest.trim())
    } else {
        (RecurrenceAnchor::Due, lower.as_str())
    };

    let (phrase, until) = split_until_clause(body);
    let (every, unit, by_weekday) = parse_phrase_core(phrase)?;
    Some(Recurrence {
        every,
        unit,
        anchor,
        from: None,
        by_weekday,
        until,
        mode: RecurrenceMode::SpawnNext,
    })
}

fn split_until_clause(body: &str) -> (&str, Option<Date>) {
    for marker in [" until ", " ending "] {
        if let Some((head, tail)) = body.split_once(marker) {
            return (head.trim(), parse_flexible_date(tail.trim()));
        }
    }
    (body.trim(), None)
}

fn parse_phrase_core(phrase: &str) -> Option<(u16, RecurrenceUnit, Vec<RecurrenceWeekday>)> {
    match phrase {
        "day" | "daily" | "매일" => return Some((1, RecurrenceUnit::Day, Vec::new())),
        "other day" => return Some((2, RecurrenceUnit::Day, Vec::new())),
        "week" | "weekly" | "매주" => return Some((1, RecurrenceUnit::Week, Vec::new())),
        "other week" | "biweekly" | "fortnight" | "격주" => {
            return Some((2, RecurrenceUnit::Week, Vec::new()));
        }
        "month" | "monthly" | "매월" | "매달" => {
            return Some((1, RecurrenceUnit::Month, Vec::new()));
        }
        "other month" => return Some((2, RecurrenceUnit::Month, Vec::new())),
        "quarter" | "quarterly" => return Some((3, RecurrenceUnit::Month, Vec::new())),
        "year" | "yearly" | "annually" | "매년" => {
            return Some((1, RecurrenceUnit::Year, Vec::new()));
        }
        "weekday" | "weekdays" | "workday" | "workdays" | "평일" => {
            return Some((
                1,
                RecurrenceUnit::Week,
                vec![
                    RecurrenceWeekday::Mon,
                    RecurrenceWeekday::Tue,
                    RecurrenceWeekday::Wed,
                    RecurrenceWeekday::Thu,
                    RecurrenceWeekday::Fri,
                ],
            ));
        }
        "weekend" | "weekends" | "주말" => {
            return Some((
                1,
                RecurrenceUnit::Week,
                vec![RecurrenceWeekday::Sat, RecurrenceWeekday::Sun],
            ));
        }
        _ => {}
    }

    let cleaned = phrase.replace(',', " ");
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    let mut idx = 0_usize;
    let mut every: u16 = 1;
    if tokens[0] == "other" {
        every = 2;
        idx = 1;
    } else if let Ok(n) = tokens[0].parse::<u32>() {
        if n == 0 {
            return None;
        }
        every = u16::try_from(n.min(u32::from(MOST_PERIODS))).unwrap_or(MOST_PERIODS);
        idx = 1;
    }
    let unit_tok = *tokens.get(idx)?;
    if let Some(unit) = parse_unit_token(unit_tok) {
        let weekdays = collect_weekdays(&tokens[idx + 1..]);
        let keep_days = if unit == RecurrenceUnit::Week {
            weekdays
        } else {
            Vec::new()
        };
        return Some((every, unit, keep_days));
    }
    let weekdays = collect_weekdays(&tokens[idx..]);
    if !weekdays.is_empty() {
        return Some((every, RecurrenceUnit::Week, weekdays));
    }
    None
}

fn parse_unit_token(tok: &str) -> Option<RecurrenceUnit> {
    match tok.trim_end_matches('s') {
        "day" | "일" => Some(RecurrenceUnit::Day),
        "week" | "wk" | "주" => Some(RecurrenceUnit::Week),
        "month" | "mo" | "개월" | "달" => Some(RecurrenceUnit::Month),
        "year" | "yr" | "년" => Some(RecurrenceUnit::Year),
        _ => None,
    }
}

fn collect_weekdays(tokens: &[&str]) -> Vec<RecurrenceWeekday> {
    let mut out = Vec::new();
    for tok in tokens {
        if let Some(wd) = parse_weekday_name(tok) {
            out.push(wd);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn parse_weekday_name(tok: &str) -> Option<RecurrenceWeekday> {
    match tok.trim_matches('.').to_lowercase().as_str() {
        "mon" | "monday" | "mo" | "월" | "월요일" => Some(RecurrenceWeekday::Mon),
        "tue" | "tues" | "tuesday" | "tu" | "화" | "화요일" => Some(RecurrenceWeekday::Tue),
        "wed" | "wednesday" | "we" | "수" | "수요일" => Some(RecurrenceWeekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" | "th" | "목" | "목요일" => {
            Some(RecurrenceWeekday::Thu)
        }
        "fri" | "friday" | "fr" | "금" | "금요일" => Some(RecurrenceWeekday::Fri),
        "sat" | "saturday" | "sa" | "토" | "토요일" => Some(RecurrenceWeekday::Sat),
        "sun" | "sunday" | "su" | "일요일" => Some(RecurrenceWeekday::Sun),
        _ => None,
    }
}

/// Microsoft Graph `todoTask.recurrence` (`patternedRecurrence`), read leniently: a
/// value of another kind than Graph writes is read past.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct MsTodoRecurrence {
    pattern: Shape<MsTodoPattern>,
    range: Shape<MsTodoRange>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct MsTodoPattern {
    #[serde(rename = "type")]
    kind: Loose,
    interval: Loose,
    days_of_week: Kept<Loose, 7>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct MsTodoRange {
    #[serde(rename = "type")]
    kind: Loose,
    start_date: Loose,
    end_date: Loose,
    number_of_occurrences: Loose,
}

/// Converts a structured Microsoft To Do `patternedRecurrence` into a [`Recurrence`] that
/// ends as its range does: on its `endDate`, or after its `numberOfOccurrences` counted
/// from the range's `startDate` (else `start`, the task's day). What a card cannot keep is
/// answered beside it.
pub(super) fn convert_ms_todo_recurrence(
    raw: &MsTodoRecurrence,
    start: Option<Date>,
) -> (Option<Recurrence>, Option<String>) {
    let Some(pat) = raw.pattern.object() else {
        return (None, None);
    };
    let kind = pat.kind.text().unwrap_or_default().to_ascii_lowercase();
    let unit = match kind.as_str() {
        "daily" => RecurrenceUnit::Day,
        "weekly" => RecurrenceUnit::Week,
        "absolutemonthly" | "relativemonthly" | "monthly" => RecurrenceUnit::Month,
        "absoluteyearly" | "relativeyearly" | "yearly" => RecurrenceUnit::Year,
        _ => return (None, None),
    };
    let interval = pat.interval.int().filter(|n| *n > 0).unwrap_or(1);
    let every = u16::try_from(interval.min(i64::from(MOST_PERIODS))).unwrap_or(MOST_PERIODS);
    let mut by_weekday = Vec::new();
    if unit == RecurrenceUnit::Week {
        by_weekday.extend(
            pat.days_of_week
                .items
                .iter()
                .filter_map(|day| day.text().and_then(parse_weekday_name)),
        );
        by_weekday.sort_unstable();
        by_weekday.dedup();
    }
    let mut note = None;
    let range = raw.range.object();
    let range_kind = range.and_then(|r| r.kind.text()).unwrap_or_default();
    let end_date = range.and_then(|r| r.end_date.text());
    let until = if range_kind.eq_ignore_ascii_case("numbered") {
        let count = range.and_then(|r| r.number_of_occurrences.int());
        let from = range
            .and_then(|r| r.start_date.text())
            .and_then(parse_flexible_date)
            .or(start);
        let until =
            count.and_then(|count| count_until(&count.to_string(), from, unit, every, &by_weekday));
        if until.is_none() {
            note = Some(format!(
                "repeats {} times in To Do: imported without the cap",
                count.map_or_else(|| "a number of".to_owned(), |count| count.to_string())
            ));
        }
        until
    } else if range_kind.eq_ignore_ascii_case("endDate") || end_date.is_some() {
        end_date.and_then(parse_flexible_date)
    } else {
        None
    };
    let recurrence = Recurrence {
        every,
        unit,
        anchor: RecurrenceAnchor::Due,
        from: None,
        by_weekday,
        until,
        mode: RecurrenceMode::SpawnNext,
    };
    (Some(recurrence), note)
}

pub(super) fn is_truthy_done(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "completed" | "complete" | "done" | "checked"
    )
}

pub(super) fn split_tag_list(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for part in raw.split([',', ';']) {
        let cleaned = part.trim().trim_start_matches(['#', '@']).trim();
        if !cleaned.is_empty()
            && tags.len() < 32
            && !tags
                .iter()
                .any(|t: &String| t.eq_ignore_ascii_case(cleaned))
        {
            tags.push(cleaned.to_owned());
        }
    }
    tags
}

pub(super) fn parse_todoist_csv_priority(raw: &str) -> Option<TaskPriority> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "p1" | "urgent" | "high" => Some(TaskPriority::P1),
        "2" | "p2" => Some(TaskPriority::P2),
        "3" | "p3" => Some(TaskPriority::P3),
        "4" | "p4" | "normal" | "low" => Some(TaskPriority::P4),
        _ => None,
    }
}

pub(super) fn parse_ticktick_priority(raw: &str) -> Option<TaskPriority> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "5" | "p1" | "high" | "urgent" => Some(TaskPriority::P1),
        "3" | "p2" | "medium" => Some(TaskPriority::P2),
        "2" | "1" | "p3" | "low" => Some(TaskPriority::P3),
        "p4" => Some(TaskPriority::P4),
        _ => None,
    }
}

pub(super) fn parse_ms_todo_priority(raw: &str) -> Option<TaskPriority> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "high" | "p1" | "1" | "urgent" => Some(TaskPriority::P1),
        "p2" | "2" | "medium" => Some(TaskPriority::P2),
        "normal" | "p3" | "3" => Some(TaskPriority::P3),
        "low" | "p4" | "4" => Some(TaskPriority::P4),
        _ => None,
    }
}
