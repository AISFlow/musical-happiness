//! Natural-language, RRULE, and structured JSON recurrence parsing for Todoist,
//! `TickTick`, and Microsoft To Do imports, and the dates of their tasks ([`dates`]).

use fvoci_model::{
    MOST_PERIODS, Recurrence, RecurrenceAnchor, RecurrenceMode, RecurrenceUnit, RecurrenceWeekday,
};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Deserialize;

use super::TaskPriority;
use super::ics_rrule::{count_until, parse_rrule};
use super::tasks_wire::{Kept, Loose, Shape};

mod dates;
#[cfg(test)]
mod tests;

use dates::parse_flexible_date;
pub(super) use dates::{build_task_date_value, start_day};

/// Parses the repeat rule of a task that begins on `start`: an `RRULE` (its `COUNT`
/// counted from `start`) or a Todoist phrase. What of it a card cannot keep is answered
/// beside it, to be said.
pub(crate) fn parse_task_recurrence(
    raw: &str,
    start: Option<Date>,
) -> (Option<Recurrence>, Option<String>) {
    let trimmed = raw.trim();
    if is_rrule(trimmed) {
        return parse_rrule(trimmed, &TimeZone::UTC, start);
    }
    (parse_task_recurrence_str(trimmed), None)
}

/// Whether `text` is an `RRULE`, and no phrase.
fn is_rrule(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    upper.starts_with("RRULE:") || upper.contains("FREQ=")
}

/// Parses a Todoist / `TickTick` / MS To Do recurring string or `RRULE:...` into a [`Recurrence`].
pub(crate) fn parse_task_recurrence_str(raw: &str) -> Option<Recurrence> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_rrule(trimmed) {
        return parse_rrule(trimmed, &TimeZone::UTC, None).0;
    }
    let lower = trimmed.to_lowercase();
    // What a phrase opens with says what the next is counted from.
    let (anchor, body) = [
        ("every!", RecurrenceAnchor::Done),
        ("after ", RecurrenceAnchor::Done),
        ("every ", RecurrenceAnchor::Due),
    ]
    .into_iter()
    .find_map(|(opens, anchor)| Some((anchor, lower.strip_prefix(opens)?.trim())))
    .unwrap_or((RecurrenceAnchor::Due, lower.as_str()));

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
    let every = |every, unit| (every, unit, Vec::new());
    let weekly = |days: &[RecurrenceWeekday]| (1, RecurrenceUnit::Week, days.to_vec());
    Some(match phrase {
        "day" | "daily" | "매일" => every(1, RecurrenceUnit::Day),
        "other day" => every(2, RecurrenceUnit::Day),
        "week" | "weekly" | "매주" => every(1, RecurrenceUnit::Week),
        "other week" | "biweekly" | "fortnight" | "격주" => every(2, RecurrenceUnit::Week),
        "month" | "monthly" | "매월" | "매달" => every(1, RecurrenceUnit::Month),
        "other month" => every(2, RecurrenceUnit::Month),
        "quarter" | "quarterly" => every(3, RecurrenceUnit::Month),
        "year" | "yearly" | "annually" | "매년" => every(1, RecurrenceUnit::Year),
        "weekday" | "weekdays" | "workday" | "workdays" | "평일" => weekly(&[
            RecurrenceWeekday::Mon,
            RecurrenceWeekday::Tue,
            RecurrenceWeekday::Wed,
            RecurrenceWeekday::Thu,
            RecurrenceWeekday::Fri,
        ]),
        "weekend" | "weekends" | "주말" => {
            weekly(&[RecurrenceWeekday::Sat, RecurrenceWeekday::Sun])
        }
        _ => return parse_counted_phrase(phrase),
    })
}

/// A phrase that counts its unit (`2 weeks`, `other month`), with the days of a week it
/// may name after it, or that names days of the week alone (`mon, wed`).
fn parse_counted_phrase(phrase: &str) -> Option<(u16, RecurrenceUnit, Vec<RecurrenceWeekday>)> {
    let cleaned = phrase.replace(',', " ");
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let (every, rest) = match *tokens.first()? {
        "other" => (2, &tokens[1..]),
        first => match first.parse::<u32>() {
            Ok(0) => return None,
            Ok(n) => (
                u16::try_from(n.min(u32::from(MOST_PERIODS))).unwrap_or(MOST_PERIODS),
                &tokens[1..],
            ),
            Err(_) => (1, &tokens[..]),
        },
    };
    if let Some(unit) = parse_unit_token(rest.first()?) {
        let weekdays = collect_weekdays(rest[1..].iter().copied());
        let keep_days = if unit == RecurrenceUnit::Week {
            weekdays
        } else {
            Vec::new()
        };
        return Some((every, unit, keep_days));
    }
    let weekdays = collect_weekdays(rest.iter().copied());
    (!weekdays.is_empty()).then_some((every, RecurrenceUnit::Week, weekdays))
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

/// The days of the week among `names`, each once, in the order of a week.
fn collect_weekdays<'a>(names: impl Iterator<Item = &'a str>) -> Vec<RecurrenceWeekday> {
    let mut days: Vec<_> = names.filter_map(parse_weekday_name).collect();
    days.sort_unstable();
    days.dedup();
    days
}

fn parse_weekday_name(tok: &str) -> Option<RecurrenceWeekday> {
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
    let by_weekday = if unit == RecurrenceUnit::Week {
        collect_weekdays(pat.days_of_week.items.iter().filter_map(Loose::text))
    } else {
        Vec::new()
    };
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
