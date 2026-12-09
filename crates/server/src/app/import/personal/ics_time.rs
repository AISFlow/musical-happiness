//! RFC 5545 iCalendar date-time, IANA/Windows `TZID`, `DURATION`, and `RRULE` parsing.

use fvoci_model::{
    JsonMap, MOST_PERIODS, Recurrence, RecurrenceAnchor, RecurrenceMode, RecurrenceUnit,
    RecurrenceWeekday, check_date_value,
};
use jiff::Span;
use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone, TimeZoneDatabase};
use serde_json::Value;

/// Parsed raw `DTSTART` or `DTEND` value with its optional `TZID` and `VALUE` parameters.
#[derive(Debug, Clone)]
pub(super) struct RawIcsTime {
    pub(super) value: String,
    pub(super) tzid: Option<String>,
    pub(super) value_kind: Option<String>,
}

/// Resolves an IANA `TZID`, vendor-prefixed path, Windows Outlook time zone name, or
/// fixed `GMT±HH:MM` / `UTC±HHMM` offset into a [`jiff::tz::TimeZone`].
pub(crate) fn resolve_iana_tz(raw: &str) -> Option<TimeZone> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let db = TimeZoneDatabase::bundled();
    if let Ok(tz) = db.get(trimmed) {
        return Some(tz);
    }
    if let Some(mapped) = windows_tz_to_iana(trimmed)
        && let Ok(tz) = db.get(mapped)
    {
        return Some(tz);
    }
    if let Some(tz) = resolve_prefixed_iana(trimmed, &db) {
        return Some(tz);
    }
    parse_fixed_offset_tz(trimmed)
}

fn resolve_prefixed_iana(trimmed: &str, db: &TimeZoneDatabase) -> Option<TimeZone> {
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    for tail_len in [3_usize, 2, 1] {
        if parts.len() >= tail_len {
            let candidate = parts[parts.len() - tail_len..].join("/");
            if let Ok(tz) = db.get(&candidate) {
                return Some(tz);
            }
        }
    }
    None
}

fn windows_tz_to_iana(name: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &str)] = &[
        ("Korea Standard Time", "Asia/Seoul"),
        ("Tokyo Standard Time", "Asia/Tokyo"),
        ("China Standard Time", "Asia/Shanghai"),
        ("Taipei Standard Time", "Asia/Taipei"),
        ("Singapore Standard Time", "Asia/Singapore"),
        ("India Standard Time", "Asia/Kolkata"),
        ("Arabian Standard Time", "Asia/Dubai"),
        ("Israel Standard Time", "Asia/Jerusalem"),
        ("Pacific Standard Time", "America/Los_Angeles"),
        ("Mountain Standard Time", "America/Denver"),
        ("US Mountain Standard Time", "America/Phoenix"),
        ("Central Standard Time", "America/Chicago"),
        ("Eastern Standard Time", "America/New_York"),
        ("Atlantic Standard Time", "America/Halifax"),
        ("E. South America Standard Time", "America/Sao_Paulo"),
        ("GMT Standard Time", "Europe/London"),
        ("W. Europe Standard Time", "Europe/Berlin"),
        ("Central Europe Standard Time", "Europe/Berlin"),
        ("Central European Standard Time", "Europe/Berlin"),
        ("Romance Standard Time", "Europe/Paris"),
        ("Russian Standard Time", "Europe/Moscow"),
        ("AUS Eastern Standard Time", "Australia/Sydney"),
        ("New Zealand Standard Time", "Pacific/Auckland"),
    ];
    if name.eq_ignore_ascii_case("UTC")
        || name.eq_ignore_ascii_case("GMT")
        || name.eq_ignore_ascii_case("Coordinated Universal Time")
        || name.eq_ignore_ascii_case("Etc/UTC")
    {
        return Some("UTC");
    }
    TABLE
        .iter()
        .find(|(win, _)| win.eq_ignore_ascii_case(name))
        .map(|(_, iana)| *iana)
}

fn parse_fixed_offset_tz(raw: &str) -> Option<TimeZone> {
    let rest = raw
        .strip_prefix("GMT")
        .or_else(|| raw.strip_prefix("gmt"))
        .or_else(|| raw.strip_prefix("UTC"))
        .or_else(|| raw.strip_prefix("utc"))
        .unwrap_or(raw)
        .trim();
    if rest.is_empty() || rest == "Z" || rest == "z" {
        return Some(TimeZone::UTC);
    }
    let (sign, digits) = if let Some(d) = rest.strip_prefix('+') {
        (1_i32, d)
    } else {
        (-1_i32, rest.strip_prefix('-')?)
    };
    let clean = digits.replace(':', "");
    // Checked before `split_at`: a byte length of 4 does not make byte 2 a char boundary.
    if !clean.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hours_str, mins_str) = match clean.len() {
        1 | 2 => (clean.as_str(), "00"),
        4 => clean.split_at(2),
        _ => return None,
    };
    let hours: i32 = hours_str.parse().ok()?;
    let mins: i32 = mins_str.parse().ok()?;
    if hours > 23 || mins > 59 {
        return None;
    }
    let total_secs = sign * (hours * 3600 + mins * 60);
    let offset = Offset::from_seconds(total_secs).ok()?;
    Some(TimeZone::fixed(offset))
}

/// Converts an event's `DTSTART`, optional `DTEND`, and optional `DURATION` into a
/// validated fvoci card `Date` property [`JsonMap`], plus the event's effective [`TimeZone`]
/// and an optional non-fatal warning message.
pub(super) fn build_ics_date_value(
    dtstart: &RawIcsTime,
    dtend: Option<&RawIcsTime>,
    duration: Option<&str>,
    calendar_tz: Option<&TimeZone>,
) -> Result<(JsonMap, TimeZone, Option<String>), String> {
    let is_all_day = dtstart
        .value_kind
        .as_deref()
        .is_some_and(|k| k.eq_ignore_ascii_case("DATE"))
        || (!dtstart.value.contains('T') && !dtstart.value.contains('t'));
    if is_all_day {
        let start = parse_ics_date(&dtstart.value)
            .ok_or_else(|| format!("invalid DTSTART date {:?}", dtstart.value))?;
        let mut map = JsonMap::new();
        map.insert("from".to_owned(), Value::String(format_date(start)));
        let end_exclusive = dtend
            .and_then(|end| parse_ics_date(&end.value))
            .or_else(|| {
                let days = duration.and_then(parse_duration_days)?;
                start.checked_add(Span::new().try_days(days).ok()?).ok()
            });
        if let Some(end_ex) = end_exclusive
            && let Ok(inclusive) = end_ex.yesterday()
            && inclusive > start
        {
            map.insert("to".to_owned(), Value::String(format_date(inclusive)));
        }
        check_date_value(&map).map_err(|e| e.to_string())?;
        let tz = calendar_tz.cloned().unwrap_or(TimeZone::UTC);
        return Ok((map, tz, None));
    }

    let (start_ms, event_tz, mut warning) = parse_ics_instant(dtstart, calendar_tz)?;
    let mut map = JsonMap::new();
    map.insert("from".to_owned(), Value::from(start_ms));

    let end_ms = if let Some(end_raw) = dtend {
        match parse_ics_instant(end_raw, Some(&event_tz)) {
            Ok((ms, _, warn)) => {
                if warning.is_none() {
                    warning = warn;
                }
                Some(ms)
            }
            Err(_) => None,
        }
    } else {
        duration
            .and_then(parse_duration_millis)
            .and_then(|delta| start_ms.checked_add(delta))
    };
    if let Some(end_val) = end_ms
        && end_val > start_ms
    {
        map.insert("to".to_owned(), Value::from(end_val));
        if check_date_value(&map).is_err() {
            map.remove("to");
        }
    }
    check_date_value(&map).map_err(|e| e.to_string())?;
    Ok((map, event_tz, warning))
}

fn parse_ics_instant(
    raw: &RawIcsTime,
    fallback_tz: Option<&TimeZone>,
) -> Result<(i64, TimeZone, Option<String>), String> {
    let text = raw.value.trim();
    let is_utc = text.ends_with('Z') || text.ends_with('z');
    let core = text.trim_end_matches(['Z', 'z']);
    let dt =
        parse_ics_datetime(core).ok_or_else(|| format!("invalid DATE-TIME {:?}", raw.value))?;
    let (tz, warning) = if is_utc {
        (TimeZone::UTC, None)
    } else if let Some(tzid) = raw.tzid.as_deref() {
        if let Some(resolved) = resolve_iana_tz(tzid) {
            (resolved, None)
        } else {
            let fb = fallback_tz.cloned().unwrap_or(TimeZone::UTC);
            (
                fb,
                Some(format!(
                    "unrecognized TZID {tzid:?}; interpreted in fallback time zone"
                )),
            )
        }
    } else {
        (fallback_tz.cloned().unwrap_or(TimeZone::UTC), None)
    };
    let ts = tz
        .to_timestamp(dt)
        .map_err(|e| format!("cannot convert {dt} in time zone: {e}"))?;
    Ok((ts.as_millisecond(), tz, warning))
}

/// Parses `YYYYMMDD` or `YYYY-MM-DD` into a [`jiff::civil::Date`] within years `1..=9999`.
pub(crate) fn parse_ics_date(raw: &str) -> Option<Date> {
    let text = raw.trim();
    let (y, m, d) = if text.len() >= 10 && text.as_bytes().get(4) == Some(&b'-') {
        (text.get(0..4)?, text.get(5..7)?, text.get(8..10)?)
    } else if text.len() >= 8 && text.get(0..8)?.bytes().all(|b| b.is_ascii_digit()) {
        (text.get(0..4)?, text.get(4..6)?, text.get(6..8)?)
    } else {
        return None;
    };
    let year: i16 = y.parse().ok()?;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let month: i8 = m.parse().ok()?;
    let day: i8 = d.parse().ok()?;
    Date::new(year, month, day).ok()
}

fn parse_ics_datetime(core: &str) -> Option<DateTime> {
    let (date_part, time_part) = core.split_once(['T', 't'])?;
    let date = parse_ics_date(date_part)?;
    let clean_time: String = time_part.chars().filter(|c| *c != ':').collect();
    let hour: i8 = clean_time.get(0..2)?.parse().ok()?;
    let minute: i8 = clean_time.get(2..4)?.parse().ok()?;
    let second: i8 = if clean_time.len() >= 6 {
        clean_time.get(4..6)?.parse().ok()?
    } else {
        0
    };
    // Clamp leap second 60 to 59 for civil time compatibility.
    let second = second.min(59);
    DateTime::new(
        date.year(),
        date.month(),
        date.day(),
        hour,
        minute,
        second,
        0,
    )
    .ok()
}

fn format_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

fn parse_duration_days(raw: &str) -> Option<i64> {
    let text = raw.trim().strip_prefix('+')?;
    parse_duration_days_inner(text)
}

fn parse_duration_days_inner(text: &str) -> Option<i64> {
    let body = text.strip_prefix(['P', 'p'])?;
    if body.contains(['T', 't']) {
        return None;
    }
    if let Some(weeks) = body.strip_suffix(['W', 'w']) {
        return weeks.parse::<i64>().ok()?.checked_mul(7);
    }
    if let Some(days) = body.strip_suffix(['D', 'd']) {
        return days.parse::<i64>().ok();
    }
    None
}

fn parse_duration_millis(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.starts_with('-') {
        return None;
    }
    let trimmed = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if let Some(days) = parse_duration_days_inner(trimmed) {
        return days.checked_mul(86_400_000);
    }
    let body = trimmed.strip_prefix(['P', 'p'])?;
    let (date_part, time_part) = match body.split_once(['T', 't']) {
        Some((d, t)) => (d, Some(t)),
        None => (body, None),
    };
    let mut total_secs: i64 = 0;
    if !date_part.is_empty() {
        let days = date_part
            .strip_suffix(['D', 'd'])
            .and_then(|d| d.parse::<i64>().ok())?;
        total_secs = total_secs.checked_add(days.checked_mul(86_400)?)?;
    }
    if let Some(mut rem) = time_part {
        for (unit, factor) in [(['H', 'h'], 3600_i64), (['M', 'm'], 60), (['S', 's'], 1)] {
            if let Some(pos) = rem.find(unit) {
                let val: i64 = rem[..pos].parse().ok()?;
                total_secs = total_secs.checked_add(val.checked_mul(factor)?)?;
                rem = &rem[pos + 1..];
            }
        }
    }
    (total_secs > 0)
        .then(|| total_secs.checked_mul(1_000))
        .flatten()
}

/// Parses an RFC 5545 `RRULE` string (`FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL`,
/// `BYDAY`, `UNTIL`) into a [`Recurrence`] and an optional degradation warning.
pub(crate) fn parse_rrule(raw: &str, event_tz: &TimeZone) -> (Option<Recurrence>, Option<String>) {
    let trimmed = raw.trim();
    let body = trimmed
        .strip_prefix("RRULE:")
        .or_else(|| trimmed.strip_prefix("rrule:"))
        .unwrap_or(trimmed);
    let mut unit: Option<RecurrenceUnit> = None;
    let mut every: u16 = 1;
    let mut raw_byday: Option<&str> = None;
    let mut until: Option<Date> = None;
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
            notes.push(format!("RRULE COUNT={val} imported without occurrence cap"));
        }
    }

    let Some(unit) = unit else {
        return (None, Some("RRULE missing FREQ".to_owned()));
    };
    let by_weekday = extract_by_weekday(unit, raw_byday, &mut notes);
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
