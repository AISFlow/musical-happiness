//! Blank-cell, placeholder, checklist parity, and guide-sheet tests for `1_일정_노트`
//! and `00_안내`.

use fvoci_model::{
    Block, Body, TripNote, TripSectionKind, TripSeedLanguage, TripSettings, new_id, note_field_map,
};
use serde_json::json;

use super::super::ooxml::read_workbook_sheets;
use super::super::{
    Reading, money_rows, note_rows, parse_workbook, trip_template_xlsx, workbook_of,
};
use super::parse_new;

#[test]
fn note_rows_ignore_map_and_check_placeholders_keep_negative_coords_and_skip_dragged_checks() {
    let notes: &[&[&str]] = &[
        &note_rows::HEADER,
        &["2026-07-10", "", "Sydney"],
        &["", "09:00", "Coffee", "-", "-", ""],
        &["-", "10:00", "Walk", "N/A", "해당없음", "—"],
        &["", "12:00", "Opera House", "-33.8688, 151.2093", "—", ""],
        &["", "", "Check-in", "", "Y", ""],
        &["", "", "Buy SIM", "", "N", ""],
        &["", "", "", "", "N", ""],
        &["", "", "", "-", "N", ""],
    ];
    let parsed = parse_new(notes, &[], "Sydney");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.notes.len(), 1);
    assert_eq!(parsed.lines, 5, "3 plain lines + 2 real checklist items");

    let doc = parsed.bundle.notes[0]
        .body
        .as_ref()
        .expect("note body")
        .document();
    let blocks = doc["content"].as_array().expect("doc content");
    assert_eq!(blocks.len(), 4, "3 paragraphs + 1 taskList: {doc}");

    let line1 = blocks[0]["content"].as_array().expect("line 1 content");
    assert_eq!(blocks[0]["type"], "paragraph");
    assert_eq!(line1.len(), 1);
    assert_eq!(line1[0]["text"], "09:00 Coffee");
    assert!(line1[0].get("marks").is_none());

    let line2_json = blocks[1].to_string();
    assert_eq!(blocks[1]["type"], "paragraph");
    assert!(!line2_json.contains("\"code\""), "{line2_json}");
    assert!(line2_json.contains("10:00 Walk"), "{line2_json}");
    assert!(line2_json.contains("\"italic\""), "{line2_json}");

    let line3 = blocks[2]["content"].as_array().expect("line 3 content");
    assert_eq!(blocks[2]["type"], "paragraph");
    assert_eq!(line3[1]["text"], "-33.8688, 151.2093");
    assert_eq!(line3[1]["marks"][0]["type"], "code");

    let tasks = blocks[3]["content"].as_array().expect("task items");
    assert_eq!(blocks[3]["type"], "taskList");
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["attrs"]["checked"], true);
    assert_eq!(tasks[1]["attrs"]["checked"], false);
}

#[test]
fn empty_checklist_items_omit_bare_check_rows_for_export_import_parity() {
    let body = Body::from_stored(json!({
        "type": "doc",
        "content": [
            {
                "type": "taskList",
                "content": [
                    {
                        "type": "taskItem",
                        "attrs": { "checked": true },
                        "content": [{ "type": "paragraph" }]
                    },
                    {
                        "type": "taskItem",
                        "attrs": { "checked": false },
                        "content": [{
                            "type": "paragraph",
                            "content": [{ "type": "text", "text": "Pack passport" }]
                        }]
                    },
                    {
                        "type": "taskItem",
                        "attrs": { "checked": false },
                        "content": [{ "type": "paragraph" }]
                    },
                    {
                        "type": "taskItem",
                        "attrs": { "checked": true },
                        "content": [{
                            "type": "paragraph",
                            "content": [{ "type": "text", "text": "Book flight" }]
                        }]
                    }
                ]
            }
        ]
    }));
    let notes = vec![TripNote::from(Block {
        id: new_id(),
        title: "Prep".to_owned(),
        fields: note_field_map(TripSectionKind::Overview, None),
        body: Some(body),
        ..Block::default()
    })];
    let first_export = note_rows::export_rows(&notes);
    assert_eq!(
        first_export.len(),
        4,
        "header + note + 2 non-empty checklist rows: {first_export:?}"
    );
    let bytes = workbook_of(
        first_export.clone(),
        money_rows::export_rows("Checklist", &TripSettings::default(), &[], &[]),
    )
    .expect("workbook");
    let parsed = parse_workbook(
        &bytes,
        "",
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::Over,
    )
    .expect("parsed");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.lines, 2);
    let reimported: Vec<TripNote> = parsed
        .bundle
        .notes
        .iter()
        .map(|seed| {
            TripNote::from(Block {
                title: seed.title.clone(),
                fields: note_field_map(seed.section_kind, seed.day_date.as_deref()),
                body: seed.body.clone(),
                ..Block::default()
            })
        })
        .collect();
    assert_eq!(note_rows::export_rows(&reimported), first_export);
}

#[test]
fn check_column_recognizes_v_emoji_and_english_done_markers() {
    let notes: &[&[&str]] = &[
        &note_rows::HEADER,
        &["2026-07-10", "", "Checklist"],
        &["", "", "Item v", "", "v", ""],
        &["", "", "Item V", "", "V", ""],
        &["", "", "Item green", "", "✅", ""],
        &["", "", "Item ballot", "", "☒", ""],
        &["", "", "Item done", "", "Done", ""],
        &["", "", "Item checked", "", "checked", ""],
        &["", "", "", "", "✅", ""],
    ];
    let parsed = parse_new(notes, &[], "Checklist");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.lines, 6);
    let doc = parsed.bundle.notes[0]
        .body
        .as_ref()
        .expect("note body")
        .document();
    let tasks = doc["content"][0]["content"].as_array().expect("task items");
    assert_eq!(tasks.len(), 6);
    for task in tasks {
        assert_eq!(task["attrs"]["checked"], true, "{task}");
    }
}

#[test]
fn guide_sheet_uses_uppercase_fvoci_and_documents_blank_cell_rules() {
    let bytes = trip_template_xlsx().expect("template");
    let book = read_workbook_sheets(&bytes, |name| name == "00_안내").expect("guide");
    assert_eq!(book.sheets.len(), 1);
    let lines: Vec<&str> = book.sheets[0]
        .rows
        .iter()
        .filter_map(|row| row.first().map(|cell| cell.text.as_ref()))
        .collect();
    assert_eq!(lines[0], "FVOCI 여행 양식 · FVOCI trip workbook");
    assert!(
        lines.iter().all(|line| !line.contains("fvoci")),
        "guide sheet must not contain lowercase 'fvoci': {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("빈칸 규칙:")),
        "Korean blank-cell guidance expected: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Blank cells:")),
        "English blank-cell guidance expected: {lines:?}"
    );
}
