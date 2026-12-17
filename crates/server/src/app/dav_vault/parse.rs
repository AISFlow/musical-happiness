//! Markdown + YAML front matter parsing for `/dav/vault/**` `PUT` requests.

use std::collections::HashSet;

use fvoci_model::knowledge::{
    PageFrontmatter, PageProperty, PropertyKind, PropertyScalar, is_address,
};
use fvoci_model::{
    AmountUnit, Body, BodyChange, ContainerKind, FieldChange, TripSectionKind, is_calendar_date,
};

use super::render::rewrite_wikilinks;
use super::tree::ContainerTree;
use crate::app::body_markdown::body_of_markdown_with_attachments;
use crate::app::import::obsidian::front_matter::{Yaml, read as read_yaml, split as split_fm};
use crate::error::AppError;

/// Reserved front matter keys that are never imported as custom Wiki [`PageProperty`] entries.
const RESERVED_WIKI_KEYS: [&str; 12] = [
    "id",
    "title",
    "icon",
    "aliases",
    "alias",
    "tags",
    "tag",
    "created",
    "updated",
    "cssclasses",
    "cssclass",
    "publish",
];

/// Parsed metadata and Markdown body extracted from an uploaded `.md` file.
#[derive(Debug, Default)]
pub(crate) struct ParsedMarkdown {
    /// Optional explicit `title` from front matter.
    pub(crate) title: Option<String>,
    /// Optional `icon` from Wiki front matter.
    pub(crate) icon: Option<String>,
    /// Wiki `aliases`, `tags`, and custom `properties` (populated when `has_front_matter`).
    pub(crate) wiki_frontmatter: Option<PageFrontmatter>,
    /// Optional Trip `section` (`overview` | `day` | `plan_b`).
    pub(crate) trip_section: Option<TripSectionKind>,
    /// Optional Trip `dayDate` change (`Set("YYYY-MM-DD")`, `Clear`, or `Keep`).
    pub(crate) trip_day_date: FieldChange<String>,
    /// Optional Journal `recordedAt` in Unix milliseconds.
    pub(crate) journal_recorded_at: Option<i64>,
    /// Optional Journal `tags` list.
    pub(crate) journal_tags: Option<Vec<String>>,
    /// Course unit `scheduledDate` change.
    pub(crate) unit_scheduled_date: FieldChange<String>,
    /// Course unit `amount` change.
    pub(crate) unit_amount: FieldChange<i64>,
    /// Course unit `amountUnit` change.
    pub(crate) unit_amount_unit: FieldChange<AmountUnit>,
    /// Raw Markdown body after front matter (UTF-8, BOM stripped).
    pub(crate) body_markdown: String,
}

/// Parses YAML front matter (if present) and body Markdown tailored to `kind`.
#[must_use]
pub(crate) fn parse_markdown(kind: ContainerKind, raw_text: &str) -> ParsedMarkdown {
    let (yaml_src, body) = split_fm(raw_text);
    let Some(yaml_src) = yaml_src else {
        return ParsedMarkdown {
            body_markdown: body.to_owned(),
            ..ParsedMarkdown::default()
        };
    };
    let read = read_yaml(yaml_src);
    let mut parsed = ParsedMarkdown {
        body_markdown: body.to_owned(),
        ..ParsedMarkdown::default()
    };
    match kind {
        ContainerKind::Wiki => extract_wiki_fm(&read.entries, &mut parsed),
        ContainerKind::Trip => extract_trip_fm(&read.entries, &mut parsed),
        ContainerKind::Journal => extract_journal_fm(&read.entries, &mut parsed),
        ContainerKind::Board => extract_board_fm(&read.entries, &mut parsed),
        ContainerKind::Course => extract_course_fm(&read.entries, &mut parsed),
        ContainerKind::Diary => {}
    }
    parsed
}

/// Converts `body_markdown` into a validated [`BodyChange`] over `current`, resolving
/// Wiki `[[path|title]]` and `![[attachment]]` links outside code fences/spans, and
/// refusing to overwrite existing `complex_blocks` (`409 Conflict`).
///
/// # Errors
///
/// Returns `409 Conflict` (`complex_blocks_use_append`) when `current` holds non-Markdown
/// complex blocks, or `400`/`413` on invalid or oversized Markdown.
pub(crate) fn parse_body_change(
    current: Option<&Body>,
    body_markdown: &str,
    tree: &ContainerTree,
) -> Result<BodyChange, AppError> {
    let rewritten = if tree.container.kind == ContainerKind::Wiki {
        rewrite_wikilinks(body_markdown, tree)
    } else {
        body_markdown.to_owned()
    };
    body_of_markdown_with_attachments(current, &rewritten, &tree.attachments)
}

/// Strips a trailing `.md` extension ASCII case-insensitively (matching `is_markdown_filename`).
#[must_use]
pub(super) fn strip_md_ext(file_name: &str) -> &str {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("md") => stem,
        _ => file_name,
    }
}

/// Derives a clean default title from a `.md` file stem according to container kind.
#[must_use]
pub(crate) fn title_from_filename(
    kind: ContainerKind,
    file_name: &str,
    existing_number: Option<u32>,
) -> String {
    let stem = strip_md_ext(file_name).trim();
    match kind {
        ContainerKind::Trip => strip_trip_filename_prefix(stem),
        ContainerKind::Journal => strip_journal_filename_prefix(stem),
        ContainerKind::Board => strip_board_filename_prefix(stem, existing_number),
        ContainerKind::Wiki | ContainerKind::Course | ContainerKind::Diary => stem.to_owned(),
    }
}

/// Infers `YYYY-MM-DD` from a Trip filename stem (e.g. `2026-12-18-Day-1` or `02-2026-12-18-Day-1`).
#[must_use]
pub(crate) fn infer_trip_day_from_filename(file_name: &str) -> Option<String> {
    let stem = strip_md_ext(file_name).trim();
    let candidate = strip_leading_digits_dash(stem).unwrap_or(stem);
    let prefix = candidate.get(..10)?;
    if is_calendar_date(prefix)
        && candidate
            .as_bytes()
            .get(10)
            .is_none_or(|b| matches!(b, b'-' | b' ' | b'_'))
    {
        return Some(prefix.to_owned());
    }
    None
}

/// Infers a Unix-millisecond timestamp from a Journal filename stem (`YYYY-MM-DD-HHMM-Title`
/// or `YYYY-MM-DD-Title`).
#[must_use]
pub(crate) fn infer_journal_recorded_at(file_name: &str) -> Option<i64> {
    let stem = strip_md_ext(file_name).trim();
    let date_part = stem.get(..10)?;
    if !is_calendar_date(date_part) {
        return None;
    }
    let rest = stem.get(10..).unwrap_or_default();
    if let Some(after_dash) = rest.strip_prefix('-')
        && let Some(hhmm) = after_dash.get(..4)
        && hhmm.bytes().all(|b| b.is_ascii_digit())
    {
        let iso = format!("{date_part}T{}:{}:00Z", &hhmm[..2], &hhmm[2..4]);
        if let Ok(ts) = iso.parse::<jiff::Timestamp>() {
            return Some(ts.as_millisecond());
        }
    }
    parse_recorded_at_str(date_part)
}

fn extract_wiki_fm(entries: &[(String, Yaml)], out: &mut ParsedMarkdown) {
    let mut fm = PageFrontmatter::default();
    let mut seen_props = HashSet::new();
    for (key, value) in entries {
        let lower = key.to_ascii_lowercase();
        match lower.as_str() {
            "title" => {
                if let Some(text) = yaml_as_text(value) {
                    out.title = Some(text);
                }
            }
            "icon" => {
                if let Some(text) = yaml_as_text(value) {
                    out.icon = Some(text);
                }
            }
            "aliases" | "alias" => fm.aliases.extend(yaml_as_list(value)),
            "tags" | "tag" => fm.tags.extend(yaml_as_list(value)),
            k if RESERVED_WIKI_KEYS.contains(&k) => {}
            _ => {
                if let Some(prop) = yaml_to_property(key, value)
                    && seen_props.insert(prop.key.to_lowercase())
                {
                    fm.properties.push(prop);
                }
            }
        }
    }
    out.wiki_frontmatter = Some(fm);
}

fn extract_trip_fm(entries: &[(String, Yaml)], out: &mut ParsedMarkdown) {
    for (key, value) in entries {
        match key.to_ascii_lowercase().as_str() {
            "title" => out.title = yaml_as_text(value),
            "section" | "sectionkind" => {
                if let Some(text) = yaml_as_text(value)
                    && let Ok(section) = text.trim().to_ascii_lowercase().parse::<TripSectionKind>()
                {
                    out.trip_section = Some(section);
                }
            }
            "daydate" | "day_date" => match value {
                Yaml::Empty => out.trip_day_date = FieldChange::Clear,
                other => {
                    if let Some(text) = yaml_as_text(other) {
                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            out.trip_day_date = FieldChange::Clear;
                        } else if is_calendar_date(trimmed) {
                            out.trip_day_date = FieldChange::Set(trimmed.to_owned());
                        }
                    }
                }
            },
            _ => {}
        }
    }
}

fn extract_journal_fm(entries: &[(String, Yaml)], out: &mut ParsedMarkdown) {
    for (key, value) in entries {
        match key.to_ascii_lowercase().as_str() {
            "title" => out.title = yaml_as_text(value),
            "recordedat" | "recorded_at" | "date" => {
                if let Some(ms) = yaml_as_timestamp_ms(value) {
                    out.journal_recorded_at = Some(ms);
                }
            }
            "tags" | "tag" => {
                out.journal_tags = Some(yaml_as_list(value));
            }
            _ => {}
        }
    }
}

fn extract_board_fm(entries: &[(String, Yaml)], out: &mut ParsedMarkdown) {
    for (key, value) in entries {
        if key.eq_ignore_ascii_case("title") {
            out.title = yaml_as_text(value);
        }
    }
}

fn extract_course_fm(entries: &[(String, Yaml)], out: &mut ParsedMarkdown) {
    for (key, value) in entries {
        match key.to_ascii_lowercase().as_str() {
            "title" => out.title = yaml_as_text(value),
            "scheduleddate" | "scheduled_date" => match value {
                Yaml::Empty => out.unit_scheduled_date = FieldChange::Clear,
                other => {
                    if let Some(text) = yaml_as_text(other) {
                        let trimmed = text.trim();
                        out.unit_scheduled_date = if trimmed.is_empty() {
                            FieldChange::Clear
                        } else {
                            FieldChange::Set(trimmed.to_owned())
                        };
                    }
                }
            },
            "amount" => match value {
                Yaml::Empty => out.unit_amount = FieldChange::Clear,
                other => {
                    if let Some(text) = yaml_as_text(other)
                        && let Ok(val) = text.trim().parse::<i64>()
                    {
                        out.unit_amount = FieldChange::Set(val);
                    }
                }
            },
            "amountunit" | "amount_unit" => match value {
                Yaml::Empty => out.unit_amount_unit = FieldChange::Clear,
                other => {
                    if let Some(text) = yaml_as_text(other) {
                        let trimmed = text.trim().to_ascii_lowercase();
                        if trimmed.is_empty() {
                            out.unit_amount_unit = FieldChange::Clear;
                        } else if let Ok(unit) = trimmed.parse::<AmountUnit>() {
                            out.unit_amount_unit = FieldChange::Set(unit);
                        }
                    }
                }
            },
            _ => {}
        }
    }
}

fn yaml_as_text(value: &Yaml) -> Option<String> {
    match value {
        Yaml::Plain(s) | Yaml::Quoted(s) => Some(s.clone()),
        Yaml::Empty | Yaml::List(_) | Yaml::Unread => None,
    }
}

fn yaml_as_list(value: &Yaml) -> Vec<String> {
    match value {
        Yaml::List(items) => items.clone(),
        Yaml::Plain(s) | Yaml::Quoted(s) if !s.trim().is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn yaml_as_timestamp_ms(value: &Yaml) -> Option<i64> {
    yaml_as_text(value).and_then(|s| parse_recorded_at_str(s.trim()))
}

fn parse_recorded_at_str(raw: &str) -> Option<i64> {
    if let Ok(ts) = raw.parse::<jiff::Timestamp>() {
        return Some(ts.as_millisecond());
    }
    if is_calendar_date(raw) {
        let iso = format!("{raw}T00:00:00Z");
        if let Ok(ts) = iso.parse::<jiff::Timestamp>() {
            return Some(ts.as_millisecond());
        }
    }
    raw.parse::<i64>().ok()
}

fn yaml_to_property(key: &str, value: &Yaml) -> Option<PageProperty> {
    let trimmed_key = key.trim();
    if trimmed_key.is_empty() {
        return None;
    }
    let (kind, scalar) = match value {
        Yaml::Plain(s) => {
            let t = s.trim();
            if t == "true" {
                (PropertyKind::Checkbox, PropertyScalar::Bool(true))
            } else if t == "false" {
                (PropertyKind::Checkbox, PropertyScalar::Bool(false))
            } else if is_calendar_date(t) {
                (PropertyKind::Date, PropertyScalar::Text(t.to_owned()))
            } else if is_address(t) {
                (PropertyKind::Url, PropertyScalar::Text(t.to_owned()))
            } else if let Ok(n) = t.parse::<f64>()
                && n.is_finite()
            {
                (PropertyKind::Number, PropertyScalar::Number(n))
            } else {
                (PropertyKind::Text, PropertyScalar::Text(s.clone()))
            }
        }
        Yaml::Quoted(s) => (PropertyKind::Text, PropertyScalar::Text(s.clone())),
        Yaml::List(_) | Yaml::Empty | Yaml::Unread => return None,
    };
    Some(PageProperty {
        key: trimmed_key.to_owned(),
        kind,
        value: scalar,
    })
}

fn strip_leading_digits_dash(stem: &str) -> Option<&str> {
    let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && stem.as_bytes().get(digits) == Some(&b'-') {
        Some(&stem[digits + 1..])
    } else {
        None
    }
}

fn strip_trip_filename_prefix(stem: &str) -> String {
    let after_idx = strip_leading_digits_dash(stem).unwrap_or(stem);
    if let Some(prefix) = after_idx.get(..10)
        && is_calendar_date(prefix)
        && let Some(rest) = after_idx.get(11..)
        && !rest.trim().is_empty()
    {
        return rest.trim().to_owned();
    }
    after_idx.trim().to_owned()
}

fn strip_journal_filename_prefix(stem: &str) -> String {
    if let Some(date) = stem.get(..10)
        && is_calendar_date(date)
        && let Some(rest) = stem.get(10..).and_then(|s| s.strip_prefix('-'))
    {
        if let Some(hhmm) = rest.get(..4)
            && hhmm.bytes().all(|b| b.is_ascii_digit())
            && let Some(after_time) = rest.get(4..).and_then(|s| s.strip_prefix('-'))
            && !after_time.trim().is_empty()
        {
            return after_time.trim().to_owned();
        }
        if !rest.trim().is_empty() {
            return rest.trim().to_owned();
        }
    }
    stem.to_owned()
}

fn strip_board_filename_prefix(stem: &str, existing_number: Option<u32>) -> String {
    if let Some(num) = existing_number {
        let prefix = format!("{num}-");
        if let Some(rest) = stem.strip_prefix(&prefix)
            && !rest.trim().is_empty()
        {
            return rest.trim().to_owned();
        }
    }
    stem.to_owned()
}
