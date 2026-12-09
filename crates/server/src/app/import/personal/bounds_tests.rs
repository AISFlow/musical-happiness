//! What the personal importers do with input made to hurt them: a Day One journal past
//! its caps, an `.ics` of many lines, and non-ASCII text where a parser slices bytes.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::time::Instant;

use fvoci_model::{BODY_MAX_NODES, new_id};
use serde_json::json;
use zip::write::SimpleFileOptions;

use super::dayone_days::{build_day_imports, build_day_imports_for_test};
use super::dayone_journal::{
    MAX_DAYONE_ENTRIES, PHOTOS_PER_ENTRY, parse_journal, read_dayone_json_entries,
};
use super::dayone_photos::PhotoCatalog;
use super::ics::{MAX_ICS_EVENTS, convert_ics_bytes};
use super::ics_lines::UnfoldedLines;
use super::ics_time::resolve_iana_tz;
use super::tasks::convert_tasks_bytes;
use crate::app::import::bundle::SafeBundle;
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportSummary};
use crate::error::{AppError, Reason};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-personal-bounds-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // A test's directory left behind is harmless: the next run makes its own.
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(dir = %self.0.display(), %error, "test directory left behind");
        }
    }
}

/// A Day One export of these journal files, opened as an import opens it.
async fn day_one_bundle(
    dir: &TempDir,
    files: &[(&str, &[u8])],
    limits: BundleLimits,
) -> SafeBundle {
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer.start_file(*name, stored).expect("start entry");
        writer.write_all(bytes).expect("write entry");
    }
    let zip_path = dir.path().join("dayone.zip");
    std::fs::write(&zip_path, writer.finish().expect("finish").into_inner()).expect("write zip");
    SafeBundle::open(&zip_path, dir.path(), limits)
        .await
        .expect("open the export")
}

#[tokio::test]
async fn a_journal_past_the_entry_cap_is_refused_at_the_cap_before_the_rest_is_read() {
    // One entry past the cap, then JSON that never ends: read whole before counting,
    // the file is refused as invalid (400); read with the cap, it stops at the cap (413).
    let mut journal = String::from("{\"entries\":[");
    for _ in 0..=MAX_DAYONE_ENTRIES {
        journal.push_str("{},");
    }
    journal.push_str("{\"text\":\"never closed");
    let dir = TempDir::new();
    let limits = BundleLimits::default();
    let bundle = day_one_bundle(&dir, &[("Journal.json", journal.as_bytes())], limits).await;
    let deadline = Instant::now() + limits.parse_timeout;
    let error = read_dayone_json_entries(&bundle, &limits, deadline)
        .await
        .expect_err("past the cap");
    assert_eq!(error.status(), 413, "{error}");
    assert_eq!(error.reason(), Some(Reason::ArchiveTooLarge), "{error}");
}

#[tokio::test]
async fn the_journals_of_an_export_hold_four_text_entries_of_json_together() {
    let limits = BundleLimits {
        max_text_entry_bytes: 1_000,
        ..BundleLimits::default()
    };
    let one = format!("{{\"entries\":[],\"pad\":\"{}\"}}", "x".repeat(900));
    let dir = TempDir::new();
    let names = ["a.json", "b.json", "c.json", "d.json", "e.json"];
    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (*name, one.as_bytes())).collect();
    let deadline = Instant::now() + limits.parse_timeout;

    let four = day_one_bundle(&dir, &files[..4], limits).await;
    let read = read_dayone_json_entries(&four, &limits, deadline).await;
    assert!(read.is_ok(), "four files of 900 bytes: {read:?}");

    let five_dir = TempDir::new();
    let five = day_one_bundle(&five_dir, &files, limits).await;
    let error = read_dayone_json_entries(&five, &limits, deadline)
        .await
        .expect_err("five files of 900 bytes pass 4,000");
    assert_eq!(error.status(), 413, "{error}");
    assert!(error.to_string().contains("4000 bytes"), "{error}");
}

/// The days of a Day One journal of these entries' texts (a day each), built within a
/// budget of `nodes`: how many days, or why not.
fn day_one_days_within(texts: &[String], nodes: usize) -> Result<usize, AppError> {
    let entries: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(day, text)| {
            json!({"uuid": format!("e{day}"), "creationDate": format!("2025-04-{:02}T08:00:00Z", day + 1), "text": text})
        })
        .collect();
    let journal = json!({ "entries": entries }).to_string();
    let limits = BundleLimits::default();
    let entries = parse_journal(
        &journal,
        limits.max_json_nesting_depth,
        MAX_DAYONE_ENTRIES,
        "Journal.json",
    )?
    .unwrap_or_default();
    let built = build_day_imports(
        entries,
        PhotoCatalog::empty_for_test(),
        &limits,
        1_780_000_000_000,
        ImportSummary::new(ImportFormat::Dayone),
        BodyBudget::new(nodes),
    )?;
    Ok(built.days.len())
}

#[test]
fn day_one_entries_are_charged_to_the_node_budget_as_each_is_converted() {
    // Ten paragraphs (a paragraph and its text each) and the rule and `HH:MM` heading
    // of their day: 23 nodes, held within a budget of 23 and refused by one of 22.
    let ten = "a\n\n".repeat(10);
    assert_eq!(
        day_one_days_within(std::slice::from_ref(&ten), 23).expect("within"),
        1
    );
    let error = day_one_days_within(std::slice::from_ref(&ten), 22).expect_err("one past");
    assert_eq!(error.status(), 413, "{error}");

    // Refused at the entry that passes the budget, before the next is read: the next is
    // more than one body may hold, which converted would be refused as such (400).
    let too_big = "a\n\n".repeat(BODY_MAX_NODES);
    let error = day_one_days_within(&[ten, too_big], 22).expect_err("past the budget");
    assert_eq!(error.status(), 413, "{error}");
    assert!(error.to_string().contains("cumulative"), "{error}");
}

#[test]
fn photos_past_the_cap_of_an_entry_are_counted_and_warned_of_not_kept() {
    let mut photos = String::new();
    for idx in 0..=PHOTOS_PER_ENTRY {
        write!(
            photos,
            "{}{{\"identifier\":\"p{idx}\"}}",
            if idx == 0 { "" } else { "," }
        )
        .expect("write to a string");
    }
    let json = format!(
        "{{\"entries\":[{{\"uuid\":\"A\",\"creationDate\":\"2025-04-12T08:00:00Z\",\
         \"text\":\"Walk.\",\"photos\":[{photos}]}}]}}"
    );
    let (days, summary) =
        build_day_imports_for_test(json.as_bytes(), 1_780_000_000_000).expect("Day One parse");
    assert_eq!(days.len(), 1, "the entry is imported");
    let past = summary
        .warnings
        .iter()
        .filter(|warning| warning.reason.contains("past the first"))
        .count();
    assert_eq!(
        past, 1,
        "one warning of the photo past the cap: {:?}",
        summary.warnings
    );
}

#[test]
fn non_ascii_offsets_and_dates_are_refused_or_kept_never_sliced() {
    assert!(
        resolve_iana_tz("+가a").is_none(),
        "a fixed offset of non-digits"
    );

    let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nSUMMARY:Lunch\n\
               DTSTART;TZID=+가a:20260501T090000\nEND:VEVENT\nEND:VCALENDAR\n";
    let draft = convert_ics_bytes(ics.as_bytes(), "a.ics", &BundleLimits::default())
        .expect("an unknown TZID falls back");
    assert_eq!(draft.cards.len(), 1, "the event is kept");

    let day_one = "{\"entries\":[{\"uuid\":\"A\",\"creationDate\":\"2025-04-12T08:00:00Z\",\
                   \"timeZone\":\"+가a\",\"text\":\"Walk.\"}]}";
    let (days, summary) =
        build_day_imports_for_test(day_one.as_bytes(), 1_780_000_000_000).expect("Day One");
    assert_eq!(days.len(), 1, "the entry is kept in UTC");
    assert!(
        summary
            .warnings
            .iter()
            .any(|w| w.reason.contains("timeZone")),
        "{:?}",
        summary.warnings
    );

    for date in ["2024-05-01 10:00 시작 부터", "K가every day"] {
        let csv = format!(
            "TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n\
             task,Plan,,1,1,,,{date},en,Asia/Seoul\n"
        );
        let draft = convert_tasks_bytes(
            csv.as_bytes(),
            "Project.csv",
            ImportFormat::Todoist,
            &BundleLimits::default(),
        )
        .unwrap_or_else(|error| panic!("{date:?}: {error}"));
        assert_eq!(draft.cards.len(), 1, "{date:?}");
    }
}

#[test]
fn an_ics_past_the_event_cap_is_refused_before_its_later_lines_are_read() {
    // The lines are read as the parser goes: the 5,001st event is refused (413) before
    // the line past 1 MiB after it, which a whole read ahead would refuse first (400).
    let mut ics = String::from("BEGIN:VCALENDAR\n");
    for _ in 0..=MAX_ICS_EVENTS {
        ics.push_str("BEGIN:VEVENT\nEND:VEVENT\n");
    }
    ics.push_str("X-LONG:");
    ics.push_str(&"a".repeat(1024 * 1024 + 1));
    ics.push_str("\nEND:VCALENDAR\n");
    let error = convert_ics_bytes(ics.as_bytes(), "many.ics", &BundleLimits::default())
        .expect_err("past the event cap");
    assert_eq!(error.status(), 413, "{error}");
}

#[test]
fn unfolding_copies_only_the_lines_that_are_folded() {
    let text = "BEGIN:VEVENT\r\nSUMMARY:Fol\r\n ded\r\n\tmore\nUID:x\n";
    let lines: Vec<Cow<'_, str>> = UnfoldedLines::new(text)
        .collect::<Result<_, _>>()
        .expect("short lines");
    let texts: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
    assert_eq!(
        texts,
        ["BEGIN:VEVENT", "SUMMARY:Foldedmore", "UID:x", ""],
        "{texts:?}"
    );
    let borrowed: Vec<bool> = lines
        .iter()
        .map(|line| matches!(line, Cow::Borrowed(_)))
        .collect();
    assert_eq!(
        borrowed,
        [true, false, true, true],
        "only the folded line is owned"
    );
}
