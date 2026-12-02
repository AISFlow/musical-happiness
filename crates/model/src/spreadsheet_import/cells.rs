//! The text of a cell read as the value of a property of a type: a box, a number, a
//! day, a web address, an email address, or choices. The same rules decide what a
//! column is inferred as ([`super::infer_column`]) and what a card is given
//! ([`super::plan_cards`]); `contracts/spreadsheet-vectors.json` holds them for the web
//! app's in-memory backend as well.

use crate::card_property::is_email_entry;
use crate::date_value::is_calendar_date;

/// The words of a checked box, in lowercase.
const CHECKED: [&str; 10] = [
    "true", "yes", "y", "1", "o", "예", "완료", "✓", "✔", "checked",
];
/// The words of an unchecked box, in lowercase.
const UNCHECKED: [&str; 9] = [
    "false",
    "no",
    "n",
    "0",
    "x",
    "아니오",
    "아니요",
    "미완료",
    "unchecked",
];

/// Whether `text` says a box is checked (`Some(true)`), unchecked (`Some(false)`), or
/// neither, in any case and around white space.
#[must_use]
pub fn parse_checkbox(text: &str) -> Option<bool> {
    let word = text.trim().to_lowercase();
    if CHECKED.contains(&word.as_str()) {
        Some(true)
    } else if UNCHECKED.contains(&word.as_str()) {
        Some(false)
    } else {
        None
    }
}

/// `text` as the value of a number property, if it is a finite number: a sign, digits
/// grouped by commas in threes or not at all, a decimal part, an exponent. The value
/// has no commas and no `+`, and a digit before its point (`.5` is `0.5`).
#[must_use]
pub fn parse_number(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let (negative, unsigned) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let whole = plain_whole(whole)?;
    if let Some(fraction) = fraction
        && (fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    if whole.is_empty() && fraction.is_none() {
        return None;
    }
    if let Some(exponent) = exponent {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }
    let mut value = String::with_capacity(trimmed.len() + 1);
    if negative {
        value.push('-');
    }
    value.push_str(if whole.is_empty() { "0" } else { &whole });
    if let Some(fraction) = fraction {
        value.push('.');
        value.push_str(fraction);
    }
    if let Some(exponent) = exponent {
        value.push('e');
        value.push_str(exponent);
    }
    let finite = value.parse::<f64>().is_ok_and(f64::is_finite);
    finite.then_some(value)
}

/// The digits of the whole part of a number without its commas: digits alone, or
/// grouped by commas in threes after one to three digits. `None` for anything else.
fn plain_whole(whole: &str) -> Option<String> {
    if !whole.contains(',') {
        return whole
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| whole.to_owned());
    }
    let mut groups = whole.split(',');
    let first = groups.next()?;
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut digits = first.to_owned();
    for group in groups {
        if group.len() != 3 || !group.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits.push_str(group);
    }
    Some(digits)
}

/// `text` as a calendar day (`YYYY-MM-DD`), if it names one: `2026-03-05`,
/// `2026.03.05`, `2026/3/5`, `2026. 3. 5.`, or `2026년 3월 5일`, with a time after it
/// (`2026-03-05 14:30`, `2026-03-05T14:30:00Z`) left out.
#[must_use]
pub fn parse_day(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let date_part = trimmed
        .split_once('T')
        .filter(|(date, _)| date.len() == 10)
        .map_or(trimmed, |(date, _)| date);
    let parts = day_parts(date_part)?;
    let [year, month, day] = parts;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let formatted = format!("{year:04}-{month:02}-{day:02}");
    is_calendar_date(&formatted).then_some(formatted)
}

/// The year, month and day a day's text names, in one of the forms of [`parse_day`];
/// a time after the day, past a space, is let go.
fn day_parts(text: &str) -> Option<[u32; 3]> {
    let korean = text.contains('년');
    let mut numbers = [0_u32; 3];
    let mut found = 0_usize;
    let mut chars = text.chars().peekable();
    while let Some(&character) = chars.peek() {
        if character.is_ascii_digit() {
            if found == 3 {
                return None;
            }
            let mut value: u32 = 0;
            let mut length = 0_usize;
            while let Some(&digit) = chars.peek() {
                let Some(digit_value) = digit.to_digit(10) else {
                    break;
                };
                value = value.checked_mul(10)?.checked_add(digit_value)?;
                length += 1;
                chars.next();
            }
            let fits = if found == 0 {
                length == 4
            } else {
                (1..=2).contains(&length)
            };
            if !fits {
                return None;
            }
            numbers[found] = value;
            found += 1;
            continue;
        }
        if found == 3 {
            // What follows the day: its own end (`.`, `일`), then a time after a space.
            let rest: String = chars.collect();
            return trailing_is_time_or_end(rest.trim_start_matches(['.', '일']))
                .then_some(numbers);
        }
        let separator = if korean {
            matches!(character, '년' | '월' | ' ')
        } else {
            matches!(character, '-' | '.' | '/' | ' ')
        };
        if !separator || found == 0 {
            return None;
        }
        chars.next();
    }
    (found == 3).then_some(numbers)
}

/// Whether what follows a day's text is nothing, or a time of day after white space.
fn trailing_is_time_or_end(rest: &str) -> bool {
    if rest.trim().is_empty() {
        return true;
    }
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let time = rest.trim();
    time.split([':', ' ', '.'])
        .next()
        .is_some_and(|hours| !hours.is_empty() && hours.len() <= 2)
        && time
            .chars()
            .all(|character| character.is_ascii_digit() || " :.APMapm오전후".contains(character))
}

/// Whether `text` is a web address: `http://` or `https://`, something after it, and no
/// white space.
#[must_use]
pub fn is_web_url(text: &str) -> bool {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty()) && !trimmed.chars().any(char::is_whitespace)
}

/// Whether `text` is an email address: `local@domain.tld`, as an email property takes.
#[must_use]
pub fn is_email_address(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && is_email_entry(trimmed)
}

/// The choices a cell of a `multiSelect` column names: what is between its commas and
/// semicolons, without white space around it, each once, in order.
#[must_use]
pub fn split_choices(text: &str) -> Vec<String> {
    let mut choices: Vec<String> = Vec::new();
    for choice in text.split([',', ';', '\n']).map(str::trim) {
        if !choice.is_empty() && !choices.iter().any(|seen| seen == choice) {
            choices.push(choice.to_owned());
        }
    }
    choices
}
