//! RFC 5545 iCalendar date-time, IANA/Windows `TZID`, and `DURATION` parsing.

use fvoci_model::{JsonMap, check_date_value};
use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone, TimeZoneDatabase};
use jiff::{Span, Timestamp};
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
                let days = duration.and_then(IcsDuration::parse)?.whole_days()?;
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
            .and_then(IcsDuration::parse)
            .and_then(|lasting| lasting.end_after(start_ms, &event_tz))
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

pub(super) fn parse_ics_datetime(core: &str) -> Option<DateTime> {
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

/// An RFC 5545 `DURATION` (3.3.6): its days, a week counted as seven, are days of the
/// calendar where the event is; its hours, minutes and seconds are exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IcsDuration {
    days: i64,
    seconds: i64,
}

impl IcsDuration {
    /// Reads `[+]P…`, its sign optional as RFC 5545 has it. A negative one, one of no
    /// time, or one with text past its units is none: an end before the start is none.
    fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix('+')
            .unwrap_or(trimmed)
            .strip_prefix(['P', 'p'])?;
        let count = |digits: &str| digits.parse::<u32>().ok().map(i64::from);
        if let Some(weeks) = body.strip_suffix(['W', 'w']) {
            let days = count(weeks)?.checked_mul(7)?;
            return (days > 0).then_some(Self { days, seconds: 0 });
        }
        let (date_part, time_part) = match body.split_once(['T', 't']) {
            Some((date, time)) => (date, Some(time)),
            None => (body, None),
        };
        let days = match date_part {
            "" => 0,
            part => count(part.strip_suffix(['D', 'd'])?)?,
        };
        let mut seconds = 0_i64;
        if let Some(mut rest) = time_part {
            for (unit, factor) in [(['H', 'h'], 3600_i64), (['M', 'm'], 60), (['S', 's'], 1)] {
                if let Some(pos) = rest.find(unit) {
                    seconds = seconds.checked_add(count(&rest[..pos])?.checked_mul(factor)?)?;
                    rest = &rest[pos + 1..];
                }
            }
            if !rest.is_empty() {
                return None;
            }
        }
        (days > 0 || seconds > 0).then_some(Self { days, seconds })
    }

    /// The days of an all-day event: none when it lasts part of a day.
    fn whole_days(self) -> Option<i64> {
        (self.seconds == 0).then_some(self.days)
    }

    /// The end of an event that lasts this long from `start_ms` in `tz`: a day across a
    /// change of offset ends at the time of day it began, not 24 hours on.
    fn end_after(self, start_ms: i64, tz: &TimeZone) -> Option<i64> {
        let start = Timestamp::from_millisecond(start_ms)
            .ok()?
            .to_zoned_datetime(tz.clone());
        let end = start
            .checked_add(Span::new().try_days(self.days).ok()?)
            .ok()?
            .checked_add(Span::new().try_seconds(self.seconds).ok()?)
            .ok()?;
        Some(end.timestamp().as_millisecond())
    }
}
