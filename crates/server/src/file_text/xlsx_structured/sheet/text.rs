//! The text a cell shows: of a number by its format, a day and a time of a serial number,
//! and a string with OOXML's escapes undone.

use jiff::civil::Date;

use super::super::{DateSystem, MAX_SERIAL_DAY, NumberKind};

/// The text a number shows in a format of `kind`: itself, a day, a day and its time, a
/// time of day, or a span of time in hours.
pub(super) fn number_text(raw: &str, kind: NumberKind, days: DateSystem) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if kind == NumberKind::Number {
        return shown_number(raw);
    }
    let Ok(value) = raw.parse::<f64>() else {
        return raw.to_owned();
    };
    if !value.is_finite() || value < 0.0 || value > MAX_SERIAL_DAY {
        return raw.to_owned();
    }
    let seconds = seconds_of_day(value);
    match kind {
        NumberKind::Number => raw.to_owned(),
        NumberKind::Time => clock(u64::from(seconds)),
        NumberKind::Elapsed => whole(value * 86_400.0)
            .and_then(|seconds| u64::try_from(seconds).ok())
            .map_or_else(|| raw.to_owned(), clock),
        NumberKind::Date | NumberKind::DateTime => {
            let Some(day) = serial_day(value, days) else {
                return raw.to_owned();
            };
            if kind == NumberKind::DateTime {
                format!("{day} {}", clock(u64::from(seconds)))
            } else {
                day
            }
        }
    }
}

/// A number as a spreadsheet shows it, to the 15 significant digits it keeps: a sum
/// stored as `0.30000000000000004` is `0.3`. The digits of its shortest form are rounded,
/// half up, so the web app's reader, which has the same digits, rounds them alike. It is
/// left as written where that changes nothing, where it is a whole number (an ID of 16
/// digits keeps its last), and where the rounded form would take an exponent (below
/// 1e-6, from 1e21), as the web app's reader writes no other.
fn shown_number(raw: &str) -> String {
    let Ok(value) = raw.parse::<f64>() else {
        return raw.to_owned();
    };
    if !value.is_finite() || value.fract() == 0.0 {
        return raw.to_owned();
    }
    let shortest = format!("{:e}", value.abs());
    let Some((mantissa, exponent)) = shortest.split_once('e') else {
        return raw.to_owned();
    };
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let (Some(kept), Some(&next), Ok(exponent)) = (
        digits.get(..SHOWN_DIGITS),
        digits.get(SHOWN_DIGITS),
        exponent.parse::<i32>(),
    ) else {
        return raw.to_owned();
    };
    let kept = kept
        .iter()
        .fold(0_u64, |sum, &digit| sum * 10 + u64::from(digit - b'0'));
    let kept = kept + u64::from(next >= b'5');
    let sign = if value < 0.0 { "-" } else { "" };
    let Ok(rounded) = format!("{sign}{kept}e{}", exponent - 14).parse::<f64>() else {
        return raw.to_owned();
    };
    if !(1e-6..1e21).contains(&rounded.abs()) {
        return raw.to_owned();
    }
    rounded.to_string()
}

/// The significant digits a spreadsheet keeps of a number.
const SHOWN_DIGITS: usize = 15;

/// The seconds into its day of a serial time, rounded to the second.
fn seconds_of_day(value: f64) -> u32 {
    let fraction = value.fract();
    // A fraction of a day is less than 86,400 seconds; rounding may reach it.
    let seconds = whole(fraction * 86_400.0).and_then(|seconds| u32::try_from(seconds).ok());
    seconds.map_or(0, |seconds| seconds.min(86_399))
}

/// `value` rounded to a whole number, as an integer: exact for any value an import
/// bounds ([`MAX_SERIAL_DAY`] days of seconds is far below 2^53).
fn whole(value: f64) -> Option<i64> {
    format!("{:.0}", value.round()).parse().ok()
}

/// A time as `HH:MM`, with `:SS` where it has seconds: of a day, or a span of time of
/// as many hours as it has (`36:00`).
fn clock(seconds: u64) -> String {
    let hours = seconds / 3_600;
    let minutes = seconds % 3_600 / 60;
    let rest = seconds % 60;
    if rest == 0 {
        format!("{hours:02}:{minutes:02}")
    } else {
        format!("{hours:02}:{minutes:02}:{rest:02}")
    }
}

/// Text with OOXML's `_xHHHH_` escapes undone in one pass, as Excel writes them in its
/// strings: `_x000D_` is a carriage return, and `_x005F_` an underscore, so that
/// `_x005F_x0041_` is the text `_x0041_`. An escape of no character (a surrogate) stays
/// as it is.
pub(super) fn unescape_text(text: &str) -> String {
    if !text.contains("_x") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        out.push_str(&rest[..at]);
        let escape = &rest[at..];
        let character = escape
            .get(2..6)
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .filter(|_| escape.as_bytes().get(6) == Some(&b'_'))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        if let Some(character) = character {
            out.push(character);
            // `_x`, four hexadecimal digits and `_`: seven bytes of ASCII.
            rest = &escape[7..];
        } else {
            out.push('_');
            rest = &escape[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The day a serial number names, as `YYYY-MM-DD`: in the 1904 date system, days after
/// 1904-01-01; in the 1900 system, day 1 is 1900-01-01 and day 60 is 1900-02-29, a day
/// that never was, so days from 61 on are a day earlier than they count. `None` before
/// day 1 of the 1900 system.
fn serial_day(value: f64, system: DateSystem) -> Option<String> {
    let days = i32::try_from(whole(value.trunc())?).ok()?;
    if system == DateSystem::From1904 {
        return shifted(Date::new(1904, 1, 1).ok()?, days);
    }
    match days {
        ..=0 => None,
        60 => Some("1900-02-29".to_owned()),
        1..=59 => shifted(Date::new(1899, 12, 31).ok()?, days),
        _ => shifted(Date::new(1899, 12, 30).ok()?, days),
    }
}

fn shifted(start: Date, days: i32) -> Option<String> {
    let day = start
        .checked_add(jiff::Span::new().days(i64::from(days)))
        .ok()?;
    Some(day.strftime("%Y-%m-%d").to_string())
}
