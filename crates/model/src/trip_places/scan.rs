//! Reading one line of a note for places: its links, its bare URLs and its
//! coordinates, with the time it starts with and the label each place takes.

use super::{NotePlace, Segment, TRIP_PLACE_LABEL_MAX_CHARS};
use crate::geo::{TripLocationSource, TripParsedLocation};
use crate::trip_geo::parse_location_text;

/// The fewest decimals each number of a pair of decimal coordinates written in a note
/// has: a pair with fewer (`12.50, 3.20`) is more likely a price than a place.
const MIN_COORDINATE_DECIMALS: usize = 3;

/// A place found on a line, before its number and line are known, and where in the
/// line's plain text it was written (to leave it out of the label).
struct Found {
    at: usize,
    span: Option<(usize, usize)>,
    link_text: Option<String>,
    parsed: TripParsedLocation,
    url: Option<String>,
}

/// Merges consecutive segments sharing the same link `href` (or both unlinked) so inline
/// marks like bold/italic never split a single map link, URL, or coordinate pair.
fn coalesce(segments: &[Segment]) -> Vec<Segment> {
    let mut merged: Vec<Segment> = Vec::with_capacity(segments.len());
    for segment in segments {
        if let Some(last) = merged.last_mut()
            && last.href == segment.href
        {
            last.text.push_str(&segment.text);
        } else {
            merged.push(segment.clone());
        }
    }
    merged
}

/// The places of one line, in the order they are written.
pub(super) fn places_of_line(segments: &[Segment]) -> Vec<NotePlace> {
    let segments = coalesce(segments);
    let mut plain = String::new();
    let mut found = Vec::new();
    for segment in &segments {
        let at = plain.len();
        if let Some(href) = &segment.href
            && let Some(parsed) = parse_location_text(href)
        {
            let shown = segment.text.trim();
            let link_text =
                (!shown.is_empty() && !is_url(shown) && parse_location_text(shown).is_none())
                    .then(|| shown.to_owned());
            found.push(Found {
                at,
                span: Some((at, at + segment.text.len())),
                link_text,
                parsed,
                url: Some(href.clone()),
            });
            plain.push_str(&segment.text);
            continue;
        }
        plain.push_str(&segment.text);
        let text_end = plain.len();
        found.extend(
            scan_text(&plain[at..text_end])
                .into_iter()
                .map(|found| Found {
                    at: found.at + at,
                    span: found.span.map(|(start, end)| (start + at, end + at)),
                    ..found
                }),
        );
    }
    found.sort_by_key(|found| found.at);
    let (time, time_end) = leading_time(&plain);
    let rest = rest_of_line(&plain, time_end, &found);
    found
        .into_iter()
        .map(|found| {
            let label = found
                .link_text
                .or_else(|| (!rest.is_empty()).then(|| rest.clone()))
                .or(found.parsed.label)
                .unwrap_or_default();
            NotePlace {
                ordinal: 0,
                line: 0,
                label: cut(&label),
                time: time.clone(),
                lat: found.parsed.lat,
                lng: found.parsed.lng,
                source: found.parsed.source,
                url: found.url,
            }
        })
        .collect()
}

/// The places written in text that is no link: bare map URLs, pairs of decimal
/// coordinates and pairs of DMS coordinates.
fn scan_text(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut taken: Vec<(usize, usize)> = Vec::new();
    for (start, end) in urls(text) {
        taken.push((start, end));
        let url = &text[start..end];
        if let Some(parsed) = parse_location_text(url) {
            found.push(Found {
                at: start,
                span: Some((start, end)),
                link_text: None,
                parsed,
                url: Some(url.to_owned()),
            });
        }
    }
    for (start, end) in dms_pairs(text).into_iter().chain(decimal_pairs(text)) {
        if !outside(&taken, start, end) {
            continue;
        }
        let Some(parsed) = parse_location_text(&text[start..end]) else {
            continue;
        };
        if matches!(
            parsed.source,
            TripLocationSource::DecimalCoords | TripLocationSource::DmsCoords
        ) {
            taken.push((start, end));
            found.push(Found {
                at: start,
                span: Some((start, end)),
                link_text: None,
                parsed,
                url: None,
            });
        }
    }
    found
}

/// Whether `start..end` overlaps none of `taken`.
fn outside(taken: &[(usize, usize)], start: usize, end: usize) -> bool {
    taken.iter().all(|&(s, e)| end <= s || start >= e)
}

fn is_url(text: &str) -> bool {
    let lower = text.get(..8).unwrap_or(text).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Where the `http://` and `https://` URLs of `text` are: each to the first space,
/// without the punctuation that ends a sentence.
fn urls(text: &str) -> Vec<(usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = lower[from..].find("http") {
        let start = from + found;
        let rest = &lower[start..];
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            from = start + 4;
            continue;
        }
        let mut end = text[start..]
            .find(char::is_whitespace)
            .map_or(text.len(), |offset| start + offset);
        while end > start
            && text[..end].ends_with(['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\''])
        {
            end -= 1;
        }
        spans.push((start, end));
        from = end.max(start + 4);
    }
    spans
}

/// Where the pairs of decimal coordinates of `text` are (`35.6572, 139.7027`): two
/// numbers with [`MIN_COORDINATE_DECIMALS`] decimals or more, a comma between them,
/// neither one the middle of a longer word or number.
fn decimal_pairs(text: &str) -> Vec<(usize, usize)> {
    let numbers = decimal_numbers(text);
    numbers
        .windows(2)
        .filter(|pair| {
            let between = &text[pair[0].1..pair[1].0];
            between.trim() == ","
        })
        .map(|pair| (pair[0].0, pair[1].1))
        .collect()
}

/// The numbers of `text` with a decimal point and [`MIN_COORDINATE_DECIMALS`] decimals,
/// with an optional sign, standing alone.
fn decimal_numbers(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut numbers = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let mut cursor = index;
        if matches!(bytes[cursor], b'-' | b'+') {
            cursor += 1;
        }
        let int_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        let int_digits = cursor - int_start;
        if int_digits == 0 || int_digits > 3 || bytes.get(cursor) != Some(&b'.') {
            index = if cursor > start { cursor } else { start + 1 };
            continue;
        }
        cursor += 1;
        let frac_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        let before_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let after_ok = cursor == bytes.len() || !is_word_byte(bytes[cursor]);
        if cursor - frac_start >= MIN_COORDINATE_DECIMALS && before_ok && after_ok {
            numbers.push((start, cursor));
        }
        index = cursor;
    }
    numbers
}

/// A byte a number standing alone is not next to: a letter, a digit, a point, or a
/// character of a URL's path or query.
fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(byte, b'.' | b'/' | b'_' | b'@' | b'=' | b'!' | b'-' | b'+')
}

/// Where the pairs of DMS coordinates of `text` are: each a number of degrees, `°`,
/// minutes and seconds, then `N`, `S`, `E` or `W`, the two next to each other.
fn dms_pairs(text: &str) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    for (degree, _) in text.match_indices('°') {
        let start = text[..degree]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_ascii_digit() || *ch == '.')
            .last()
            .map_or(degree, |(at, _)| at);
        if start == degree {
            continue;
        }
        let after = degree + '°'.len_utf8();
        let mut end = None;
        for (offset, ch) in text[after..].char_indices() {
            if matches!(ch, 'N' | 'S' | 'E' | 'W') {
                end = Some(after + offset + 1);
                break;
            }
            if !(ch.is_ascii_digit() || ch.is_whitespace() || "'\".′″’”".contains(ch)) {
                break;
            }
        }
        if let Some(end) = end {
            parts.push((start, end));
        }
    }
    parts
        .windows(2)
        .filter(|pair| {
            text[pair[0].1..pair[1].0]
                .trim()
                .trim_matches(',')
                .trim()
                .is_empty()
        })
        .map(|pair| (pair[0].0, pair[1].1))
        .collect()
}

/// The time a line starts with (`9:05` or `09:05`, then nothing, a space or a dash),
/// written `HH:MM`, and where it ends.
fn leading_time(line: &str) -> (Option<String>, usize) {
    let trimmed = line.trim_start();
    let skipped = line.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let hour_digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if !(1..=2).contains(&hour_digits)
        || bytes.get(hour_digits) != Some(&b':')
        || bytes.len() < hour_digits + 3
        || !bytes[hour_digits + 1..hour_digits + 3]
            .iter()
            .all(u8::is_ascii_digit)
    {
        return (None, 0);
    }
    let end = hour_digits + 3;
    if trimmed[end..]
        .chars()
        .next()
        .is_some_and(|ch| !(ch.is_whitespace() || "-–—~·".contains(ch)))
    {
        return (None, 0);
    }
    let hour: u32 = trimmed[..hour_digits].parse().unwrap_or(99);
    let minute: u32 = trimmed[hour_digits + 1..end].parse().unwrap_or(99);
    if hour > 23 || minute > 59 {
        return (None, 0);
    }
    (Some(format!("{hour:02}:{minute:02}")), skipped + end)
}

/// The words of a line besides its time and the places written in it, without the
/// separators around them.
fn rest_of_line(line: &str, time_end: usize, found: &[Found]) -> String {
    let mut spans: Vec<(usize, usize)> = found.iter().filter_map(|found| found.span).collect();
    spans.push((0, time_end));
    spans.sort_unstable();
    let mut rest = String::new();
    let mut at = 0;
    for (start, end) in spans {
        if start > at {
            rest.push_str(&line[at..start]);
            rest.push(' ');
        }
        at = at.max(end);
    }
    rest.push_str(&line[at.min(line.len())..]);
    let words: Vec<&str> = rest.split_whitespace().collect();
    words
        .join(" ")
        .trim_matches(|ch: char| ch.is_whitespace() || "-–—~·:;.!?|,()[]→".contains(ch))
        .to_owned()
}

/// `label` cut to [`TRIP_PLACE_LABEL_MAX_CHARS`] characters.
fn cut(label: &str) -> String {
    label.chars().take(TRIP_PLACE_LABEL_MAX_CHARS).collect()
}
