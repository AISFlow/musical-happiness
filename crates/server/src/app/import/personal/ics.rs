//! Bounded pure-Rust RFC 5545 iCalendar (`.ics`) parser and `Board` converter (`<= 16 MiB`,
//! `<= 5,000` `VEVENT`s).

use std::collections::HashSet;
use std::path::Path;

use jiff::tz::TimeZone;

use super::ics_time::{RawIcsTime, build_ics_date_value, parse_rrule, resolve_iana_tz};
use super::{BoardDraft, DraftCard, PrimaryView, decode_utf8_input, file_stem_or, normalize_title};
use crate::app::import::bundle::read_bounded_file;
use crate::app::import::markdown::{
    BodyContext, ExternalOnlyResolver, blocks_to_body, markdown_to_blocks,
};
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::{AppError, Reason};
use fvoci_model::new_id;

/// Hard byte ceiling on an uploaded `.ics` file (`16 MiB`).
pub(crate) const MAX_ICS_BYTES: u64 = 16 * 1024 * 1024;
/// Hard ceiling on total `VEVENT` blocks in a single `.ics` file (`5,000`).
pub(crate) const MAX_ICS_EVENTS: usize = 5_000;
/// Hard ceiling on a single unfolded RFC 5545 logical content line (`1 MiB`).
const MAX_UNFOLDED_LINE_BYTES: usize = 1024 * 1024;
/// Maximum nested component stack depth inside `VCALENDAR`.
const MAX_COMPONENT_DEPTH: usize = 16;
const COL_SCHEDULED: &str = "Scheduled";
const COL_DONE: &str = "Done";

/// Reads and converts an `.ics` file at `path` into a [`BoardDraft`].
pub(super) async fn convert_ics_file(
    path: &Path,
    file_name: &str,
    limits: &BundleLimits,
) -> Result<BoardDraft, AppError> {
    let cap = MAX_ICS_BYTES.min(limits.max_text_entry_bytes);
    let bytes = read_bounded_file(path, cap).await?;
    let name = file_name.to_owned();
    let limits = *limits;
    tokio::task::spawn_blocking(move || convert_ics_bytes(&bytes, &name, &limits))
        .await
        .map_err(|error| AppError::internal(format_args!("ics conversion task failed: {error}")))?
}

/// Parses raw `.ics` bytes into a [`BoardDraft`].
pub(crate) fn convert_ics_bytes(
    bytes: &[u8],
    file_name: &str,
    limits: &BundleLimits,
) -> Result<BoardDraft, AppError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_ICS_BYTES {
        return Err(
            AppError::too_large("iCalendar file exceeds 16 MiB", MAX_ICS_BYTES)
                .with_reason(Reason::ArchiveTooLarge),
        );
    }
    let text = decode_utf8_input(bytes, "iCalendar (.ics)")?;
    let parsed = parse_vcalendar(text)?;

    let mut summary = ImportSummary::new(ImportFormat::Ics);
    let fallback_title = file_stem_or(file_name, "Imported Calendar");
    let raw_cal_title = parsed
        .calendar_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&fallback_title);
    let board_title = normalize_title(raw_cal_title, "Imported Calendar", &mut summary);

    let mut body_budget = BodyBudget::default();
    let mut seen_uids = HashSet::new();
    let mut cards = Vec::with_capacity(parsed.events.len());
    let mut all_tags = Vec::new();
    let mut seen_tags = HashSet::new();
    let mut has_location = false;

    for raw_ev in parsed.events {
        if raw_ev
            .status
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("CANCELLED"))
        {
            let label = raw_ev.summary.as_deref().unwrap_or("Cancelled event");
            summary.push_skipped(
                ImportWarningCode::ClosedItemSkipped,
                label,
                "cancelled VEVENT skipped",
            );
            continue;
        }
        let effective_uid = raw_ev.effective_uid();
        if let Some(ref uid) = effective_uid
            && !seen_uids.insert(uid.clone())
        {
            let label = raw_ev.summary.as_deref().unwrap_or(uid.as_str());
            summary.push_skipped(
                ImportWarningCode::DuplicateSkipped,
                label,
                format!("duplicate iCalendar UID skipped: {uid}"),
            );
            continue;
        }

        let Some(card) = build_event_card(
            raw_ev,
            effective_uid,
            parsed.calendar_tz.as_ref(),
            limits,
            &mut body_budget,
            &mut summary,
        )?
        else {
            continue;
        };
        if card.location.is_some() {
            has_location = true;
        }
        for tag in &card.tags {
            if seen_tags.insert(tag.to_lowercase()) {
                all_tags.push(tag.clone());
            }
        }
        cards.push(card);
    }

    Ok(BoardDraft {
        format: ImportFormat::Ics,
        board_title,
        board_description: String::new(),
        primary_view: PrimaryView::Calendar,
        columns: vec![COL_SCHEDULED.to_owned(), COL_DONE.to_owned()],
        done_column: COL_DONE.to_owned(),
        has_priority: false,
        has_location,
        tags: all_tags,
        cards,
        comments: Vec::new(),
        summary,
    })
}

fn build_event_card(
    ev: RawVEvent,
    effective_uid: Option<String>,
    calendar_tz: Option<&TimeZone>,
    limits: &BundleLimits,
    body_budget: &mut BodyBudget,
    summary: &mut ImportSummary,
) -> Result<Option<DraftCard>, AppError> {
    let raw_summary = ev.summary.as_deref().unwrap_or("Untitled event");
    let title = normalize_title(raw_summary, "Untitled event", summary);

    let (date_value, event_tz) = if let Some(ref dtstart) = ev.dtstart {
        match build_ics_date_value(
            dtstart,
            ev.dtend.as_ref(),
            ev.duration.as_deref(),
            calendar_tz,
        ) {
            Ok((map, tz, warn)) => {
                if let Some(reason) = warn {
                    summary.push_warning(ImportWarningCode::ContentTruncated, &title, reason);
                }
                (Some(map), tz)
            }
            Err(reason) => {
                summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    &title,
                    format!("event skipped due to invalid DTSTART: {reason}"),
                );
                return Ok(None);
            }
        }
    } else {
        (None, calendar_tz.cloned().unwrap_or(TimeZone::UTC))
    };

    let recurrence = if let Some(ref rrule) = ev.rrule {
        let (parsed_rec, warn) = parse_rrule(rrule, &event_tz);
        if let Some(reason) = warn {
            summary.push_warning(ImportWarningCode::MarkdownDegraded, &title, reason);
        }
        parsed_rec
    } else {
        None
    };

    let body = if let Some(desc) = ev
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut resolver = ExternalOnlyResolver;
        let converted = markdown_to_blocks(
            desc,
            BodyContext::Document,
            limits.max_markdown_depth,
            &mut resolver,
        )?;
        for notice in converted.notices {
            summary.push_warning(notice.code, &title, notice.reason);
        }
        let built = blocks_to_body(converted.nodes)?;
        body_budget.charge(built.as_ref())?;
        built
    } else {
        None
    };

    let location = ev
        .location
        .map(|loc| loc.trim().to_owned())
        .filter(|loc| !loc.is_empty());

    Ok(Some(DraftCard {
        temp_id: new_id(),
        parent_temp_id: None,
        title,
        column: Some(COL_SCHEDULED.to_owned()),
        is_done: false,
        priority: None,
        date_value,
        location,
        tags: ev.categories,
        recurrence,
        ics_uid: effective_uid,
        body,
    }))
}

#[derive(Debug, Default)]
struct ParsedCalendar {
    calendar_name: Option<String>,
    calendar_tz: Option<TimeZone>,
    events: Vec<RawVEvent>,
}

#[derive(Debug, Default)]
struct RawVEvent {
    uid: Option<String>,
    recurrence_id: Option<String>,
    summary: Option<String>,
    description: Option<String>,
    location: Option<String>,
    status: Option<String>,
    dtstart: Option<RawIcsTime>,
    dtend: Option<RawIcsTime>,
    duration: Option<String>,
    rrule: Option<String>,
    categories: Vec<String>,
}

impl RawVEvent {
    fn effective_uid(&self) -> Option<String> {
        let uid = self
            .uid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        match self
            .recurrence_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(rec_id) => Some(format!("{uid}#{rec_id}")),
            None => Some(uid.to_owned()),
        }
    }
}

fn parse_vcalendar(text: &str) -> Result<ParsedCalendar, AppError> {
    let lines = unfold_ics_lines(text)?;
    let mut saw_vcalendar = false;
    let mut stack: Vec<String> = Vec::new();
    let mut out = ParsedCalendar::default();
    let mut current_event: Option<RawVEvent> = None;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, params, value)) = split_content_line(&line) else {
            continue;
        };
        if name.eq_ignore_ascii_case("BEGIN") {
            let comp = value.trim().to_ascii_uppercase();
            if stack.len() >= MAX_COMPONENT_DEPTH {
                return Err(AppError::bad_request(
                    "iCalendar nesting depth exceeds maximum",
                ));
            }
            if comp == "VCALENDAR" {
                saw_vcalendar = true;
            } else if comp == "VEVENT" && stack.last().map(String::as_str) == Some("VCALENDAR") {
                if out.events.len() >= MAX_ICS_EVENTS {
                    return Err(AppError::too_large(
                        format_args!("iCalendar export has more than {MAX_ICS_EVENTS} VEVENTs"),
                        u64::try_from(MAX_ICS_EVENTS).unwrap_or(5_000),
                    )
                    .with_reason(Reason::ArchiveTooLarge));
                }
                current_event = Some(RawVEvent::default());
            }
            stack.push(comp);
            continue;
        }
        if name.eq_ignore_ascii_case("END") {
            let comp = value.trim().to_ascii_uppercase();
            if stack.pop().as_deref() != Some(comp.as_str()) {
                return Err(AppError::bad_request(format_args!(
                    "mismatched iCalendar END:{comp}"
                )));
            }
            if comp == "VEVENT"
                && stack.last().map(String::as_str) == Some("VCALENDAR")
                && let Some(ev) = current_event.take()
            {
                out.events.push(ev);
            }
            continue;
        }
        match stack.last().map(String::as_str) {
            Some("VCALENDAR") => apply_calendar_prop(&mut out, name, value),
            Some("VEVENT") => {
                if let Some(ev) = current_event.as_mut() {
                    apply_vevent_prop(ev, name, &params, value);
                }
            }
            _ => {}
        }
    }

    if !saw_vcalendar || !stack.is_empty() {
        return Err(AppError::bad_request(
            "file is not a complete RFC 5545 VCALENDAR document",
        ));
    }
    Ok(out)
}

fn apply_calendar_prop(cal: &mut ParsedCalendar, name: &str, value: &str) {
    if (name.eq_ignore_ascii_case("X-WR-CALNAME") || name.eq_ignore_ascii_case("NAME"))
        && cal.calendar_name.is_none()
    {
        let unescaped = unescape_ics_text(value);
        if !unescaped.trim().is_empty() {
            cal.calendar_name = Some(unescaped);
        }
    } else if name.eq_ignore_ascii_case("X-WR-TIMEZONE") && cal.calendar_tz.is_none() {
        cal.calendar_tz = resolve_iana_tz(&unescape_ics_text(value));
    }
}

fn apply_vevent_prop(ev: &mut RawVEvent, name: &str, params: &[(String, String)], value: &str) {
    match name.to_ascii_uppercase().as_str() {
        "UID" => ev.uid = Some(unescape_ics_text(value)),
        "RECURRENCE-ID" => ev.recurrence_id = Some(value.trim().to_owned()),
        "SUMMARY" => ev.summary = Some(unescape_ics_text(value)),
        "DESCRIPTION" => ev.description = Some(unescape_ics_text(value)),
        "LOCATION" => ev.location = Some(unescape_ics_text(value)),
        "STATUS" => ev.status = Some(unescape_ics_text(value)),
        "DTSTART" => ev.dtstart = Some(raw_ics_time_of(params, value)),
        "DTEND" => ev.dtend = Some(raw_ics_time_of(params, value)),
        "DURATION" => ev.duration = Some(value.trim().to_owned()),
        "RRULE" if ev.rrule.is_none() => ev.rrule = Some(value.trim().to_owned()),
        "CATEGORIES" => {
            for raw_cat in split_unescaped_commas(value) {
                let cat = unescape_ics_text(raw_cat).trim().to_owned();
                if !cat.is_empty() && ev.categories.len() < 32 && !ev.categories.contains(&cat) {
                    ev.categories.push(cat);
                }
            }
        }
        _ => {}
    }
}

fn raw_ics_time_of(params: &[(String, String)], value: &str) -> RawIcsTime {
    let p = |wanted: &str| {
        params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(wanted))
            .map(|(_, v)| v.clone())
    };
    RawIcsTime {
        value: value.trim().to_owned(),
        tzid: p("TZID"),
        value_kind: p("VALUE"),
    }
}

/// Unfolds RFC 5545 Section 3.1 `CRLF` and `LF` line continuations (leading space or tab).
pub(crate) fn unfold_ics_lines(text: &str) -> Result<Vec<String>, AppError> {
    let mut out: Vec<String> = Vec::new();
    for raw_line in text.split('\n') {
        let physical = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(rest) = physical.strip_prefix([' ', '\t'])
            && let Some(prev) = out.last_mut()
        {
            if prev.len().saturating_add(rest.len()) > MAX_UNFOLDED_LINE_BYTES {
                return Err(AppError::bad_request(
                    "unfolded iCalendar line exceeds 1 MiB limit",
                ));
            }
            prev.push_str(rest);
            continue;
        }
        if physical.len() > MAX_UNFOLDED_LINE_BYTES {
            return Err(AppError::bad_request(
                "iCalendar content line exceeds 1 MiB limit",
            ));
        }
        out.push(physical.to_owned());
    }
    Ok(out)
}

type IcsParams = Vec<(String, String)>;
type SplitContentLine<'a> = (&'a str, IcsParams, &'a str);

fn split_content_line(line: &str) -> Option<SplitContentLine<'_>> {
    let mut in_quotes = false;
    let colon = line.bytes().position(|b| {
        if b == b'"' {
            in_quotes = !in_quotes;
        }
        b == b':' && !in_quotes
    })?;
    let (head, rest) = line.split_at(colon);
    let segments = split_outside_quotes(head, b';');
    let name = segments.first().copied()?.trim();
    if name.is_empty() {
        return None;
    }
    let params = segments[1..]
        .iter()
        .filter_map(|seg| seg.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect();
    Some((name, params, &rest[1..]))
}

fn split_outside_quotes(input: &str, sep: u8) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut in_quotes = false;
    for (idx, byte) in input.bytes().enumerate() {
        if byte == b'"' {
            in_quotes = !in_quotes;
        } else if byte == sep && !in_quotes {
            parts.push(&input[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&input[start..]);
    parts
}

fn split_unescaped_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0_usize;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ',' {
            parts.push(&input[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&input[start..]);
    parts
}

/// Unescapes RFC 5545 `TEXT` escape sequences (`\\`, `\n`, `\N`, `\;`, `\,`).
pub(crate) fn unescape_ics_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some('\\') | None => out.push('\\'),
                Some(';') => out.push(';'),
                Some(',') => out.push(','),
                Some(other) => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    out
}
