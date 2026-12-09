//! RFC 5545 `RRULE`s (3.3.10) read into a [`Recurrence`]: what a card's recurrence can
//! hold is kept, what it cannot is said in a warning.

use fvoci_model::{
    MOST_PERIODS, Recurrence, RecurrenceAnchor, RecurrenceMode, RecurrenceUnit, RecurrenceWeekday,
};
use jiff::Span;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::ics_time::{parse_ics_date, parse_ics_datetime};

/// Parses an RFC 5545 `RRULE` string (`FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL`,
/// `BYDAY`, `UNTIL`, `COUNT`) of a series that begins on `start` into a [`Recurrence`] and
/// an optional degradation warning.
pub(crate) fn parse_rrule(
    raw: &str,
    event_tz: &TimeZone,
    start: Option<Date>,
) -> (Option<Recurrence>, Option<String>) {
    let trimmed = raw.trim();
    let body = trimmed
        .strip_prefix("RRULE:")
        .or_else(|| trimmed.strip_prefix("rrule:"))
        .unwrap_or(trimmed);
    let mut unit: Option<RecurrenceUnit> = None;
    let mut every: u16 = 1;
    let mut raw_byday: Option<&str> = None;
    let mut until: Option<Date> = None;
    let mut count: Option<&str> = None;
    let mut notes: Vec<String> = Vec::new();

    for part in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        let val = val.trim();
        if key.eq_ignore_ascii_case("FREQ") {
            unit = match val.to_ascii_uppercase().as_str() {
                "DAILY" => Some(RecurrenceUnit::Day),
                "WEEKLY" => Some(RecurrenceUnit::Week),
                "MONTHLY" => Some(RecurrenceUnit::Month),
                "YEARLY" => Some(RecurrenceUnit::Year),
                other => {
                    return (
                        None,
                        Some(format!("unsupported RRULE frequency `{other}` skipped")),
                    );
                }
            };
        } else if key.eq_ignore_ascii_case("INTERVAL") {
            match val.parse::<u32>() {
                Ok(0) | Err(_) => {
                    return (
                        None,
                        Some(format!("invalid RRULE INTERVAL `{val}` skipped")),
                    );
                }
                Ok(n) if n > u32::from(MOST_PERIODS) => {
                    every = MOST_PERIODS;
                    notes.push(format!("RRULE INTERVAL clamped to {MOST_PERIODS}"));
                }
                Ok(n) => {
                    every = u16::try_from(n).unwrap_or(MOST_PERIODS);
                }
            }
        } else if key.eq_ignore_ascii_case("BYDAY") {
            raw_byday = Some(val);
        } else if key.eq_ignore_ascii_case("UNTIL") {
            until = parse_rrule_until(val, event_tz);
            if until.is_none() {
                notes.push(format!("unrecognized RRULE UNTIL `{val}` ignored"));
            }
        } else if key.eq_ignore_ascii_case("COUNT") {
            count = Some(val);
        } else if !key.eq_ignore_ascii_case("WKST") {
            // `BYMONTHDAY`, `BYMONTH`, `BYSETPOS` and the rest: a card repeats on none.
            notes.push(format!("RRULE {key}={val} skipped"));
        }
    }

    let Some(unit) = unit else {
        return (None, Some("RRULE missing FREQ".to_owned()));
    };
    let by_weekday = extract_by_weekday(unit, raw_byday, &mut notes);
    if let Some(val) = count
        && until.is_none()
    {
        until = count_until(val, start, unit, every, &by_weekday);
        if until.is_none() {
            notes.push(format!("RRULE COUNT={val} imported without occurrence cap"));
        }
    }
    let warning = (!notes.is_empty()).then(|| notes.join("; "));
    (
        Some(Recurrence {
            every,
            unit,
            anchor: RecurrenceAnchor::Due,
            from: None,
            by_weekday,
            until,
            mode: RecurrenceMode::SpawnNext,
        }),
        warning,
    )
}

/// The day of the last of `count` occurrences (`COUNT`) of a series that begins on
/// `start` and steps `every` `unit`s, as the inclusive `until` a card's recurrence ends
/// at: a series of so many is one that ends on that day. None for a count that is no
/// number above 0, one past year 9999, and a weekly series on days of the week, whose
/// count is not a number of steps.
pub(super) fn count_until(
    count: &str,
    start: Option<Date>,
    unit: RecurrenceUnit,
    every: u16,
    by_weekday: &[RecurrenceWeekday],
) -> Option<Date> {
    let steps = count.parse::<u32>().ok()?.checked_sub(1)?;
    if !by_weekday.is_empty() {
        return None;
    }
    let steps = i64::from(steps).checked_mul(i64::from(every))?;
    let span = match unit {
        RecurrenceUnit::Day => Span::new().try_days(steps),
        RecurrenceUnit::Week => Span::new().try_weeks(steps),
        RecurrenceUnit::Month => Span::new().try_months(steps),
        RecurrenceUnit::Year => Span::new().try_years(steps),
    };
    start?.checked_add(span.ok()?).ok()
}

fn extract_by_weekday(
    unit: RecurrenceUnit,
    raw_byday: Option<&str>,
    notes: &mut Vec<String>,
) -> Vec<RecurrenceWeekday> {
    let Some(byday) = raw_byday.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if unit != RecurrenceUnit::Week {
        notes.push(format!("RRULE BYDAY={byday} on non-weekly rule simplified"));
        return Vec::new();
    }
    let mut days = Vec::new();
    let mut had_ordinal = false;
    for token in byday.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(wd) = parse_ics_weekday(token) {
            days.push(wd);
        } else {
            had_ordinal = true;
        }
    }
    if had_ordinal {
        notes.push(format!("ordinal BYDAY token in `{byday}` simplified"));
    }
    days.sort_unstable();
    days.dedup();
    days
}

fn parse_ics_weekday(token: &str) -> Option<RecurrenceWeekday> {
    match token.to_ascii_uppercase().as_str() {
        "MO" => Some(RecurrenceWeekday::Mon),
        "TU" => Some(RecurrenceWeekday::Tue),
        "WE" => Some(RecurrenceWeekday::Wed),
        "TH" => Some(RecurrenceWeekday::Thu),
        "FR" => Some(RecurrenceWeekday::Fri),
        "SA" => Some(RecurrenceWeekday::Sat),
        "SU" => Some(RecurrenceWeekday::Sun),
        _ => None,
    }
}

fn parse_rrule_until(val: &str, event_tz: &TimeZone) -> Option<Date> {
    if !val.contains(['T', 't']) {
        return parse_ics_date(val);
    }
    let is_utc = val.ends_with(['Z', 'z']);
    let core = val.trim_end_matches(['Z', 'z']);
    let dt = parse_ics_datetime(core)?;
    if is_utc {
        let ts = TimeZone::UTC.to_timestamp(dt).ok()?;
        let local = event_tz.to_datetime(ts).date();
        (1..=9999).contains(&local.year()).then_some(local)
    } else {
        (1..=9999).contains(&dt.year()).then(|| dt.date())
    }
}
