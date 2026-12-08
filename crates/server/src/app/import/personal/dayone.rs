//! Day One (`.zip` JSON + `photos/`) -> personal-space `Diary` (`ContainerKind::Diary`)
//! importer with streaming blob accounting, local `YYYY-MM-DD` timezone fidelity, and
//! non-destructive `HH:MM` divider merging.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use fvoci_model::{
    DiaryDate, ENTRIES_PER_DIARY, ENTRY_DAYS_AHEAD, ENTRY_NOTE_MAX_CHARS, FileRecord,
};
use fvoci_store::DiaryDayImport;
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use super::dayone_photos::{
    DayOneEntry, EntryAssetResolver, PhotoCatalog, read_dayone_json_entries,
};
use super::ics_time::resolve_iana_tz;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::markdown::{
    BodyContext, blocks_to_body, markdown_to_blocks, text_heading, text_paragraph,
};
use crate::app::import::markdown_nodes::{BodyBudget, image_node};
use crate::app::import::staged_blobs::StagedBlobs;
use crate::app::import::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarningCode, truncate_chars,
};
use crate::app::{App, Changes};
use crate::auth::now_millis;
use crate::error::AppError;

/// Maximum Day One entries imported from a single `.zip` archive.
pub(crate) const MAX_DAYONE_ENTRIES: usize = 20_000;

/// Imports a Day One `.zip` export at `path` into `diary_id` inside personal `workspace_id`.
pub(super) async fn import_dayone_zip(
    app: &App,
    path: &Path,
    org_id: &str,
    workspace_id: &str,
    diary_id: &str,
    user_id: &str,
    limits: BundleLimits,
) -> Result<ImportSummary, AppError> {
    let flat_limits = BundleLimits {
        max_nested_zip_depth: 0,
        max_nested_zips: 0,
        ..limits
    };
    let deadline = Instant::now() + flat_limits.parse_timeout;
    let temp_root = app.config().tmp_dir();
    let bundle = SafeBundle::open(path, &temp_root, flat_limits).await?;

    let mut summary = ImportSummary::new(ImportFormat::Dayone);
    let raw_entries = read_dayone_json_entries(&bundle, &flat_limits, deadline).await?;
    if raw_entries.is_empty() {
        summary.container_ids = vec![diary_id.to_owned()];
        return Ok(summary);
    }

    let mut catalog = PhotoCatalog::from_bundle(
        &bundle,
        org_id,
        diary_id,
        user_id,
        flat_limits.max_file_bytes,
    );
    let (day_imports, imported_entries) = build_day_imports(
        raw_entries,
        &mut catalog,
        &flat_limits,
        now_millis(),
        &mut summary,
    )?;
    let mut prepared_files = catalog.prepared_files;
    if day_imports.is_empty() {
        summary.container_ids = vec![diary_id.to_owned()];
        return Ok(summary);
    }

    let staged_blobs = StagedBlobs::stream_bundle_files(
        app,
        Some(&bundle),
        &mut prepared_files,
        flat_limits.max_file_bytes,
    )
    .await?;

    let records: Vec<FileRecord> = prepared_files.into_iter().map(|f| f.record).collect();
    let day_keys: Vec<String> = day_imports.iter().map(|d| d.date.to_string()).collect();
    let commit_res =
        commit_diary_days(app, diary_id, &day_keys, day_imports, &records, user_id).await;
    let outcome = match commit_res {
        Ok(outcome) => {
            staged_blobs.settle();
            outcome
        }
        Err(error) => {
            staged_blobs.give_up().await;
            return Err(error);
        }
    };

    if !outcome.entries.is_empty() {
        app.tell(Changes::in_workspace(workspace_id).changed(outcome.entries));
    }
    summary.imported.entries = imported_entries;
    summary.imported.files = records.len();
    summary.container_ids = vec![diary_id.to_owned()];
    Ok(summary)
}

async fn commit_diary_days(
    app: &App,
    diary_id: &str,
    day_keys: &[String],
    day_imports: Vec<DiaryDayImport>,
    records: &[FileRecord],
    user_id: &str,
) -> Result<fvoci_store::DiaryImportOutcome, AppError> {
    let existing_rooms = app
        .store()
        .diary_entry_rooms_for_days(diary_id, day_keys)
        .await?;
    if existing_rooms.is_empty() {
        let _structure = app.collab().changing_structure(app, diary_id).await;
        Ok(app
            .store()
            .import_diary_entries(diary_id, day_imports, records, ENTRIES_PER_DIARY, user_id)
            .await?)
    } else {
        let diary_id = diary_id.to_owned();
        let records = records.to_vec();
        let user_id = user_id.to_owned();
        app.collab()
            .write_whole(app, existing_rooms, async move |inner| {
                Ok(inner
                    .store()
                    .import_diary_entries(
                        &diary_id,
                        day_imports,
                        &records,
                        ENTRIES_PER_DIARY,
                        &user_id,
                    )
                    .await?)
            })
            .await
    }
}

struct DayEntryPiece {
    timestamp_ms: i64,
    seq: usize,
    hh_mm: String,
    nodes: Vec<Value>,
    weather: String,
    place: String,
}

#[cfg(test)]
pub(crate) type TestDayTriple = (String, String, String);

#[cfg(test)]
pub(crate) fn build_day_imports_for_test(
    json_bytes: &[u8],
    now_ms: i64,
) -> Result<(Vec<TestDayTriple>, ImportSummary), AppError> {
    let entries_val: Value = serde_json::from_slice(json_bytes)
        .map_err(|e| AppError::bad_request(format_args!("bad json: {e}")))?;
    let raw_entries: Vec<DayOneEntry> = serde_json::from_value(
        entries_val
            .get("entries")
            .cloned()
            .unwrap_or(Value::Array(Vec::new())),
    )
    .map_err(|e| AppError::bad_request(format_args!("bad entries: {e}")))?;
    let mut summary = ImportSummary::new(ImportFormat::Dayone);
    let mut empty_catalog = PhotoCatalog::empty_for_test();
    let (days, _) = build_day_imports(
        raw_entries,
        &mut empty_catalog,
        &BundleLimits::default(),
        now_ms,
        &mut summary,
    )?;
    let triples = days
        .into_iter()
        .map(|d| {
            (
                d.date.to_string(),
                d.fresh_body.text(),
                d.append_body.text(),
            )
        })
        .collect();
    Ok((triples, summary))
}

fn build_day_imports(
    raw_entries: Vec<DayOneEntry>,
    catalog: &mut PhotoCatalog,
    limits: &BundleLimits,
    now_ms: i64,
    summary: &mut ImportSummary,
) -> Result<(Vec<DiaryDayImport>, usize), AppError> {
    let mut by_day: BTreeMap<DiaryDate, Vec<DayEntryPiece>> = BTreeMap::new();
    let mut body_budget = BodyBudget::default();
    let mut imported_count = 0_usize;

    for (seq, entry) in raw_entries.into_iter().enumerate() {
        let label = if entry.uuid.trim().is_empty() {
            format!("entry #{}", seq + 1)
        } else {
            entry.uuid.trim().to_owned()
        };
        let Some((diary_date, hh_mm, ts_ms)) =
            resolve_entry_local_day(&entry, &label, now_ms, summary)
        else {
            continue;
        };
        let nodes = build_entry_nodes(&entry, &label, catalog, limits, summary)?;
        if nodes.is_empty() {
            continue;
        }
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
            nodes,
            weather,
            place,
        });
    }

    let mut days = Vec::with_capacity(by_day.len());
    for (date, mut pieces) in by_day {
        pieces.sort_by_key(|p| (p.timestamp_ms, p.seq));
        let day_import = assemble_single_day(date, pieces, &mut body_budget)?;
        days.push(day_import);
    }
    Ok((days, imported_count))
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
    for p in &entry.photos {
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
    let mut sorted_photos = entry.photos.clone();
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
        .iter()
        .map(|t| t.trim().trim_start_matches('#').trim())
        .filter(|t| !t.is_empty())
        .take(24)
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
    body_budget: &mut BodyBudget,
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
        append_nodes.extend(piece.nodes.iter().cloned());

        if multi {
            if idx > 0 {
                fresh_nodes.push(json!({"type": "horizontalRule"}));
            }
            fresh_nodes.push(text_heading(3, &piece.hh_mm));
        }
        fresh_nodes.extend(piece.nodes);
    }

    let fresh_body = blocks_to_body(fresh_nodes)?
        .ok_or_else(|| AppError::bad_request("Day One entry produced an empty body"))?;
    let append_body = blocks_to_body(append_nodes)?
        .ok_or_else(|| AppError::bad_request("Day One append entry produced an empty body"))?;
    body_budget.charge(Some(&fresh_body))?;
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
