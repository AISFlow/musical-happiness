//! Day One entries -> one [`DiaryDayImport`] per local calendar day: each entry on the
//! `YYYY-MM-DD` of its own recorded time zone, the entries of a day in time order under
//! `HH:MM` headers, their photos resolved against the bundle's `photos/`.

use std::collections::{BTreeMap, HashMap, HashSet};

use fvoci_model::{BodyNode, DiaryDate, ENTRY_DAYS_AHEAD, ENTRY_NOTE_MAX_CHARS};
use fvoci_store::personal_imports::DiaryDayImport;
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::dayone_journal::{DayOneEntry, PHOTOS_PER_ENTRY, TAGS_PER_ENTRY};
use super::dayone_photos::{EntryAssetResolver, PhotoCatalog};
use super::ics_time::resolve_iana_tz;
use crate::app::import::markdown::{
    BodyContext, blocks_to_body, markdown_to_blocks, text_heading, text_paragraph,
};
use crate::app::import::markdown_nodes::{BodyBudget, image_node};
use crate::app::import::staged::PreparedFile;
use crate::app::import::summary::{BundleLimits, ImportSummary, ImportWarningCode, truncate_chars};
use crate::error::AppError;

/// The days built of an export's entries, with what they took to build.
pub(super) struct BuiltDays {
    pub(super) days: Vec<DiaryDayImport>,
    /// Entries that made it into a day.
    pub(super) entries: usize,
    /// The photos the days show, to stream before they are written.
    pub(super) files: Vec<PreparedFile>,
    pub(super) summary: ImportSummary,
}

/// The nodes a day puts before each of its entries: a horizontal rule and an `HH:MM`
/// heading holding its text.
const ENTRY_FRAMING_NODES: usize = 3;

struct DayEntryPiece {
    timestamp_ms: i64,
    seq: usize,
    hh_mm: String,
    nodes: Vec<BodyNode>,
    weather: String,
    place: String,
}

#[cfg(test)]
pub(crate) type TestDayTriple = (String, String, String);

/// Builds the days of one journal's JSON, read as an import reads it, with no photos.
#[cfg(test)]
pub(crate) fn build_day_imports_for_test(
    json_bytes: &[u8],
    now_ms: i64,
) -> Result<(Vec<TestDayTriple>, ImportSummary), AppError> {
    use super::dayone_journal::{MAX_DAYONE_ENTRIES, parse_journal};
    use crate::app::import::summary::ImportFormat;

    let limits = BundleLimits::default();
    let text = std::str::from_utf8(json_bytes)
        .map_err(|e| AppError::bad_request(format_args!("not UTF-8: {e}")))?;
    let raw_entries = parse_journal(
        text,
        limits.max_json_nesting_depth,
        MAX_DAYONE_ENTRIES,
        "test.json",
    )?
    .unwrap_or_default();
    let summary = ImportSummary::new(ImportFormat::Dayone);
    let built = build_day_imports(
        raw_entries,
        PhotoCatalog::empty_for_test(),
        &limits,
        now_ms,
        summary,
        BodyBudget::default(),
    )?;
    let triples = built
        .days
        .into_iter()
        .map(|d| {
            (
                d.date.to_string(),
                d.fresh_body.text(),
                d.append_body.text(),
            )
        })
        .collect();
    Ok((triples, built.summary))
}

/// Builds the days of `raw_entries`. CPU-bound: run it off the async workers.
///
/// Each entry's nodes are charged to `body_budget` as soon as they are converted, with
/// the rule and `HH:MM` heading its day puts before them: an export whose entries pass it
/// is refused at the entry that does, before the next is read.
pub(super) fn build_day_imports(
    raw_entries: Vec<DayOneEntry>,
    mut catalog: PhotoCatalog,
    limits: &BundleLimits,
    now_ms: i64,
    mut summary: ImportSummary,
    mut body_budget: BodyBudget,
) -> Result<BuiltDays, AppError> {
    let mut by_day: BTreeMap<DiaryDate, Vec<DayEntryPiece>> = BTreeMap::new();
    let mut imported_count = 0_usize;

    for (seq, entry) in raw_entries.into_iter().enumerate() {
        let label = if entry.uuid.trim().is_empty() {
            format!("entry #{}", seq + 1)
        } else {
            entry.uuid.trim().to_owned()
        };
        let Some((diary_date, hh_mm, ts_ms)) =
            resolve_entry_local_day(&entry, &label, now_ms, &mut summary)
        else {
            continue;
        };
        let nodes = build_entry_nodes(&entry, &label, &mut catalog, limits, &mut summary)?;
        if nodes.is_empty() {
            continue;
        }
        body_budget.charge_nodes(&nodes, ENTRY_FRAMING_NODES)?;
        let weather = clean_diary_note(
            &entry
                .weather
                .map_or_else(String::new, |w| w.conditions_description),
        );
        let place = clean_diary_note(&entry.location.map_or_else(String::new, |loc| {
            if loc.place_name.trim().is_empty() {
                loc.locality_name
            } else {
                loc.place_name
            }
        }));
        imported_count += 1;
        by_day.entry(diary_date).or_default().push(DayEntryPiece {
            timestamp_ms: ts_ms,
            seq,
            hh_mm,
            nodes: nodes.into_iter().map(BodyNode).collect(),
            weather,
            place,
        });
    }

    let mut days = Vec::with_capacity(by_day.len());
    for (date, mut pieces) in by_day {
        pieces.sort_by_key(|p| (p.timestamp_ms, p.seq));
        let day_import = assemble_single_day(date, pieces)?;
        days.push(day_import);
    }
    Ok(BuiltDays {
        days,
        entries: imported_count,
        files: catalog.prepared_files,
        summary,
    })
}

fn resolve_entry_local_day(
    entry: &DayOneEntry,
    label: &str,
    now_ms: i64,
    summary: &mut ImportSummary,
) -> Option<(DiaryDate, String, i64)> {
    let tz = if entry.time_zone.trim().is_empty() {
        TimeZone::UTC
    } else if let Some(resolved) = resolve_iana_tz(&entry.time_zone) {
        resolved
    } else {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            label,
            format!(
                "unrecognized Day One timeZone {:?}; used UTC",
                entry.time_zone
            ),
        );
        TimeZone::UTC
    };
    let ts = parse_dayone_timestamp(&entry.creation_date, &tz).or_else(|| {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            label,
            format!("invalid Day One creationDate {:?}", entry.creation_date),
        );
        None
    })?;
    let local = tz.to_datetime(ts);
    let Some(diary_date) = DiaryDate::new(local.year(), local.month(), local.day()) else {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            label,
            "diary date out of supported year range 1..=9999",
        );
        return None;
    };
    let latest = DiaryDate::of_utc_millis(now_ms).and_then(|d| d.plus_days(ENTRY_DAYS_AHEAD));
    if latest.is_some_and(|max| diary_date > max) {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            label,
            format!("future diary date `{diary_date}` skipped"),
        );
        return None;
    }
    let hh_mm = format!("{:02}:{:02}", local.hour(), local.minute());
    Some((diary_date, hh_mm, ts.as_millisecond()))
}

fn parse_dayone_timestamp(raw: &str, fallback_tz: &TimeZone) -> Option<Timestamp> {
    let trimmed = raw.trim();
    if let Ok(ts) = trimmed.parse::<Timestamp>() {
        return Some(ts);
    }
    let dt: DateTime = trimmed
        .replace(' ', "T")
        .trim_end_matches(['Z', 'z'])
        .parse()
        .ok()?;
    fallback_tz.to_timestamp(dt).ok()
}

fn build_entry_nodes(
    entry: &DayOneEntry,
    label: &str,
    catalog: &mut PhotoCatalog,
    limits: &BundleLimits,
    summary: &mut ImportSummary,
) -> Result<Vec<Value>, AppError> {
    let mut id_to_md5 = HashMap::new();
    for p in &entry.photos.kept {
        let id = p.identifier.trim().to_lowercase();
        let md5 = p.md5.trim().to_lowercase();
        if !id.is_empty() && !md5.is_empty() {
            id_to_md5.insert(id, md5);
        }
    }
    let mut resolver = EntryAssetResolver {
        catalog,
        id_to_md5,
        used_tokens: HashSet::new(),
        pending_error: None,
    };
    let mut nodes = Vec::new();
    if !entry.text.trim().is_empty() {
        let converted = markdown_to_blocks(
            &entry.text,
            BodyContext::Document,
            limits.max_markdown_depth,
            &mut resolver,
        )?;
        if let Some(err) = resolver.pending_error.take() {
            return Err(err);
        }
        for notice in converted.notices {
            summary.push_warning(notice.code, label, notice.reason);
        }
        nodes.extend(converted.nodes);
    }
    let used = resolver.used_tokens;
    if entry.photos.past > 0 {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            label,
            format!(
                "{} photos past the first {PHOTOS_PER_ENTRY} of the entry were not imported",
                entry.photos.past
            ),
        );
    }
    let mut sorted_photos = entry.photos.kept.clone();
    sorted_photos.sort_by_key(|p| p.order_in_entry);
    for photo in sorted_photos {
        let id_low = photo.identifier.trim().to_lowercase();
        let md5_low = photo.md5.trim().to_lowercase();
        if (!id_low.is_empty() && used.contains(&id_low))
            || (!md5_low.is_empty() && used.contains(&md5_low))
        {
            continue;
        }
        let lookup = if md5_low.is_empty() {
            &id_low
        } else {
            &md5_low
        };
        if lookup.is_empty() {
            continue;
        }
        if let Some(file_id) = catalog.resolve_token(lookup)? {
            nodes.push(image_node(&file_id, ""));
        } else {
            summary.push_warning(
                ImportWarningCode::MissingLocalAsset,
                label,
                format!("Day One photo `{lookup}` was not found in `photos/`"),
            );
        }
    }
    if let Some(meta_line) = format_entry_meta(entry) {
        nodes.push(text_paragraph(&meta_line));
    }
    Ok(nodes)
}

fn format_entry_meta(entry: &DayOneEntry) -> Option<String> {
    let clean_tags: Vec<String> = entry
        .tags
        .kept
        .iter()
        .map(|t| t.trim().trim_start_matches('#').trim())
        .filter(|t| !t.is_empty())
        .take(TAGS_PER_ENTRY)
        .map(|t| format!("#{t}"))
        .collect();
    match (entry.starred, clean_tags.is_empty()) {
        (false, true) => None,
        (true, true) => Some("★".to_owned()),
        (false, false) => Some(clean_tags.join(" ")),
        (true, false) => Some(format!("★ · {}", clean_tags.join(" "))),
    }
}

fn assemble_single_day(
    date: DiaryDate,
    pieces: Vec<DayEntryPiece>,
) -> Result<DiaryDayImport, AppError> {
    let weather = pieces
        .iter()
        .find_map(|p| (!p.weather.is_empty()).then(|| p.weather.clone()))
        .unwrap_or_default();
    let place = pieces
        .iter()
        .find_map(|p| (!p.place.is_empty()).then(|| p.place.clone()))
        .unwrap_or_default();

    let mut fresh_nodes = Vec::new();
    let mut append_nodes = Vec::new();
    let multi = pieces.len() > 1;
    for (idx, piece) in pieces.into_iter().enumerate() {
        append_nodes.push(json!({"type": "horizontalRule"}));
        append_nodes.push(text_heading(3, &piece.hh_mm));
        append_nodes.extend(piece.nodes.iter().map(|node| node.0.clone()));

        if multi {
            if idx > 0 {
                fresh_nodes.push(json!({"type": "horizontalRule"}));
            }
            fresh_nodes.push(text_heading(3, &piece.hh_mm));
        }
        fresh_nodes.extend(piece.nodes.into_iter().map(|node| node.0));
    }

    let fresh_body = blocks_to_body(fresh_nodes)?
        .ok_or_else(|| AppError::bad_request("Day One entry produced an empty body"))?;
    let append_body = blocks_to_body(append_nodes)?
        .ok_or_else(|| AppError::bad_request("Day One append entry produced an empty body"))?;
    Ok(DiaryDayImport {
        date,
        fresh_body,
        append_body,
        weather,
        place,
    })
}

fn clean_diary_note(raw: &str) -> String {
    let single_line: String = raw
        .chars()
        .filter(|c| *c != '\0')
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    truncate_chars(single_line.trim(), ENTRY_NOTE_MAX_CHARS)
}
