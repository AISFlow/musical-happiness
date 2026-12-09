//! What every tracker's reader does to text: plain text written as Markdown, the days
//! and times trackers write, and the bound of one text.

use fvoci_model::{BODY_MAX_BYTES, JsonMap, TABLE_MAX_COLUMNS, check_date_value};
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use serde_json::Value;

/// The most bytes of one description or comment converted (of JSON, or of a CSV cell):
/// twice what a body holds ([`BODY_MAX_BYTES`]), so that no text read of one is larger
/// than that allows. A longer one is left out of its issue, and the summary tells so.
pub(crate) const MOST_TEXT_BYTES: usize = 2 * BODY_MAX_BYTES;

/// `text` escaped so that Markdown reads every letter of it as text: each ASCII
/// punctuation mark behind a backslash, which `CommonMark` reads as the mark itself.
pub(crate) fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for letter in text.chars() {
        if letter.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(letter);
    }
    out
}

/// The longest run of `letter` in `text`: a fence or code span of more is not closed by
/// any of it.
pub(crate) fn longest_run(text: &str, letter: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for found in text.chars() {
        run = if found == letter { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// Plain text as Markdown: each line escaped ([`escape_markdown`]) and its leading
/// spaces dropped, lines of one paragraph kept apart by hard breaks, and blank lines
/// between paragraphs.
pub(crate) fn plain_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut paragraph = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            if paragraph {
                out.push_str("\n\n");
            }
            paragraph = false;
            continue;
        }
        if paragraph {
            out.push_str("\\\n");
        }
        out.push_str(&escape_markdown(line));
        paragraph = true;
    }
    out.trim_end().to_owned()
}

/// How many times as long as its source the Markdown of a text may grow (past
/// [`MARKDOWN_SLACK`]) before the text is written as plain text instead: more than
/// quotes, callouts, tables and escapes add to a source that means them.
const MARKDOWN_GROWTH: usize = 4;

/// The bytes of Markdown any text may take besides [`MARKDOWN_GROWTH`]'s: a short
/// text's callouts and table rows.
const MARKDOWN_SLACK: usize = 4096;

/// The most bytes of Markdown a text whose source is `source` bytes long is written as;
/// past it the text is written as plain text.
pub(crate) const fn markdown_bound(source: usize) -> usize {
    source
        .saturating_mul(MARKDOWN_GROWTH)
        .saturating_add(MARKDOWN_SLACK)
}

/// Rows of cells (each the Markdown of one line, its `|` escaped) as a Markdown table
/// whose first row is its header, each row filled out to the widest. A table wider than
/// [`TABLE_MAX_COLUMNS`], which no body holds as a table, is written as a paragraph of
/// each row's cells instead: filling it out would cost its rows times its width. `""`
/// for no cells.
pub(crate) fn markdown_table(rows: Vec<Vec<String>>) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    if width > usize::from(TABLE_MAX_COLUMNS) {
        return rows
            .into_iter()
            .filter(|row| row.iter().any(|cell| !cell.trim().is_empty()))
            .map(|row| row.join(" \\| "))
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for (at, mut row) in rows.into_iter().enumerate() {
        row.resize(width, String::new());
        lines.push(format!("| {} |", row.join(" | ")));
        if at == 0 {
            lines.push(format!("|{}", " --- |".repeat(width)));
        }
    }
    lines.join("\n")
}

/// The day `raw` names, as `YYYY-MM-DD`: an RFC 3339 time (its UTC day), a day
/// (`2024-06-03`, maybe followed by a time), or Jira's `03/Jun/24` (maybe followed by a
/// time).
pub(crate) fn parse_day(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(timestamp) = raw.parse::<jiff::Timestamp>() {
        return Some(TimeZone::UTC.to_datetime(timestamp).date().to_string());
    }
    if let Some(prefix) = raw.get(..10)
        && raw
            .get(10..)
            .is_none_or(|rest| rest.is_empty() || rest.starts_with([' ', 'T']))
        && is_day(prefix)
    {
        return Some(prefix.to_owned());
    }
    jira_day(raw).map(|day| day.to_string())
}

/// When `raw` says something happened, in milliseconds since the epoch: an RFC 3339
/// time, a time with an offset (`2024-06-03T09:00:00.000+0000`), a day and time read as
/// UTC (`2024-06-03 09:00`), or Jira's `03/Jun/24 9:00 AM` read as UTC.
pub(crate) fn parse_millis(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let at = if let Ok(timestamp) = raw.parse::<jiff::Timestamp>() {
        timestamp
    } else if let Ok(zoned) = jiff::fmt::strtime::parse("%Y-%m-%dT%H:%M:%S%.f%z", raw)
        .and_then(|parsed| parsed.to_timestamp())
    {
        zoned
    } else if let Ok(civil) = raw.parse::<DateTime>() {
        TimeZone::UTC.to_timestamp(civil).ok()?
    } else {
        let (day, time) = raw.split_once(' ').unwrap_or((raw, ""));
        let day = jira_day(day)?;
        let time = jira_time(time).unwrap_or(Time::midnight());
        TimeZone::UTC.to_timestamp(day.to_datetime(time)).ok()?
    };
    Some(at.as_millisecond()).filter(|&millis| millis > 0)
}

/// Whether `text` is a day a card's date takes.
fn is_day(text: &str) -> bool {
    let mut value = JsonMap::new();
    value.insert("from".to_owned(), Value::String(text.to_owned()));
    check_date_value(&value).is_ok()
}

/// Jira's day `03/Jun/24` (or `03/Jun/2024`), whatever follows a space.
fn jira_day(raw: &str) -> Option<Date> {
    let head = raw.split_whitespace().next()?;
    let mut parts = head.split('/');
    let day: i8 = parts.next()?.parse().ok()?;
    let month = month_of(parts.next()?)?;
    let year: i16 = parts.next()?.parse().ok()?;
    let year = if year < 100 { 2000 + year } else { year };
    if parts.next().is_some() {
        return None;
    }
    Date::new(year, month, day).ok()
}

/// Jira's time of day `9:00 AM` (or `21:00`).
fn jira_time(raw: &str) -> Option<Time> {
    let mut words = raw.split_whitespace();
    let (hour, minute) = words.next()?.split_once(':')?;
    let mut hour: i8 = hour.parse().ok()?;
    let minute: i8 = minute.get(..2).unwrap_or(minute).parse().ok()?;
    match words.next().map(str::to_ascii_uppercase).as_deref() {
        Some("PM") if hour < 12 => hour += 12,
        Some("AM") if hour == 12 => hour = 0,
        _ => {}
    }
    Time::new(hour, minute, 0, 0).ok()
}

/// The month a three-letter English name names.
fn month_of(name: &str) -> Option<i8> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let name = name.get(..3)?.to_ascii_lowercase();
    let index = MONTHS.iter().position(|month| *month == name)?;
    i8::try_from(index + 1).ok()
}

/// The first line of an imported comment: who wrote it (at most 100 characters,
/// `알 수 없음` where no one is named) and, where known, when, as text.
pub(crate) fn attribution(author: &str, created_at: Option<i64>) -> String {
    let author = author.trim();
    let author = if author.is_empty() {
        "알 수 없음"
    } else {
        author
    };
    let author = fvoci_model::first_chars(author, 100);
    match created_at.and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok()) {
        Some(at) => format!("가져옴: {author} · {}", at.strftime("%Y-%m-%d %H:%M UTC")),
        None => format!("가져옴: {author}"),
    }
}

/// `text` where it is at most [`MOST_TEXT_BYTES`] long; else `None`, its leaving out
/// (as `what` of the issue `key`) told in `skipped`.
pub(crate) fn within_bound<'a>(
    text: &'a str,
    what: &str,
    key: &str,
    skipped: &mut Vec<(String, String)>,
) -> Option<&'a str> {
    if text.len() <= MOST_TEXT_BYTES {
        return Some(text);
    }
    skipped.push((
        key.to_owned(),
        format!(
            "{what} is left out: it is more than {MOST_TEXT_BYTES} bytes, more than a body holds"
        ),
    ));
    None
}

/// `raw` trimmed, or `None` for a blank one.
pub(crate) fn non_blank(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
