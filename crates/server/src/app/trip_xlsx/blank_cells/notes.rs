//! Blank-cell, placeholder, checklist parity, and guide-sheet tests for `1_일정_노트`
//! and `00_안내`.

use std::io::{Cursor, Read as _};

use fvoci_model::{
    Block, Body, TripNote, TripSectionKind, TripSeedLanguage, TripSettings, new_id, note_field_map,
};
use serde_json::json;
use zip::ZipArchive;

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

fn is_wide_char(ch: char) -> bool {
    matches!(
        u32::from(ch),
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
    )
}

fn display_width(text: &str) -> usize {
    text.chars()
        .map(|ch| if is_wide_char(ch) { 2 } else { 1 })
        .sum()
}

fn zip_part(archive: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> String {
    let mut entry = archive
        .by_name(path)
        .unwrap_or_else(|err| panic!("missing zip part {path}: {err}"));
    let mut text = String::new();
    entry
        .read_to_string(&mut text)
        .unwrap_or_else(|err| panic!("unreadable zip part {path}: {err}"));
    text
}

#[test]
fn guide_sheet_uses_uppercase_fvoci_and_documents_blank_cell_rules() {
    let bytes = trip_template_xlsx().expect("template");
    let book = read_workbook_sheets(&bytes, |name| name == "00_안내").expect("guide");
    assert_eq!(book.sheets.len(), 1);
    let guide_rows = &book.sheets[0].rows;
    assert_eq!(
        guide_rows[0][0].text.as_ref(),
        "FVOCI 여행 양식 · FVOCI trip workbook"
    );

    let all_cells: Vec<&str> = guide_rows
        .iter()
        .flat_map(|row| row.iter().map(|cell| cell.text.as_ref()))
        .collect();
    assert!(
        all_cells.iter().all(|text| !text.contains("fvoci")),
        "guide sheet must not contain lowercase 'fvoci': {all_cells:?}"
    );
    assert!(
        all_cells.iter().any(|text| text.contains("빈칸 규칙:")),
        "Korean blank-cell guidance expected: {all_cells:?}"
    );
    assert!(
        all_cells.iter().any(|text| text.contains("Blank cells:")),
        "English blank-cell guidance expected: {all_cells:?}"
    );
    assert!(
        all_cells
            .iter()
            .any(|text| text.contains("예산(기준 통화)")),
        "Budget label '예산(기준 통화)' expected in guide sheet: {all_cells:?}"
    );
    assert!(
        all_cells.iter().any(|text| text.contains("금액 지정")),
        "Exact split mode keyword '금액 지정' expected in guide sheet: {all_cells:?}"
    );
    for (row_idx, row) in guide_rows.iter().enumerate() {
        for (col_idx, cell) in row.iter().enumerate() {
            let width = display_width(cell.text.as_ref());
            let limit = if row_idx > 0 && col_idx == 0 { 24 } else { 105 };
            assert!(
                width <= limit,
                "00_안내 row {} col {} exceeds {limit} display columns ({width}): {:?}",
                row_idx + 1,
                col_idx + 1,
                cell.text
            );
        }
    }
}

#[test]
fn template_workbook_includes_ooxml_styles_workbook_pr_merges_and_header_styles() {
    let bytes = trip_template_xlsx().expect("template");
    let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).expect("valid xlsx zip");
    let content_types = zip_part(&mut archive, "[Content_Types].xml");
    assert!(
        content_types.contains(
            "PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\""
        ),
        "missing styles content-type override: {content_types}"
    );
    let rels = zip_part(&mut archive, "xl/_rels/workbook.xml.rels");
    assert!(
        rels.contains("Id=\"rIdStyles\"")
            && rels.contains(
                "Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\""
            )
            && rels.contains("Target=\"styles.xml\""),
        "missing styles relationship: {rels}"
    );
    let workbook_xml = zip_part(&mut archive, "xl/workbook.xml");
    assert!(
        workbook_xml.contains("<workbookPr/><sheets>"),
        "missing <workbookPr/> before <sheets>: {workbook_xml}"
    );
    let styles_xml = zip_part(&mut archive, "xl/styles.xml");
    for expected in [
        "<fonts count=\"3\">",
        "<fills count=\"3\">",
        "<borders count=\"2\">",
        "<cellXfs count=\"4\">",
        "name val=\"맑은 고딕\"",
        "wrapText=\"1\"",
    ] {
        assert!(
            styles_xml.contains(expected),
            "styles.xml missing {expected:?}: {styles_xml}"
        );
    }
    let none_pos = styles_xml
        .find("patternType=\"none\"")
        .expect("missing mandatory none fill");
    let gray_pos = styles_xml
        .find("patternType=\"gray125\"")
        .expect("missing mandatory gray125 fill");
    let solid_pos = styles_xml
        .find("patternType=\"solid\"")
        .expect("missing solid header fill");
    assert!(
        none_pos < gray_pos && gray_pos < solid_pos,
        "ECMA-376 requires none and gray125 fills before solid fill: {styles_xml}"
    );
    let sheet1 = zip_part(&mut archive, "xl/worksheets/sheet1.xml");
    for expected in [
        "width=\"28\"",
        "width=\"108\"",
        "ht=\"28\" customHeight=\"1\"",
        "ht=\"24\" customHeight=\"1\"",
        "ht=\"34\" customHeight=\"1\"",
        "<mergeCells count=\"1\"><mergeCell ref=\"A1:B1\"/></mergeCells>",
        "s=\"1\"",
        "s=\"2\"",
        "s=\"3\"",
    ] {
        assert!(
            sheet1.contains(expected),
            "sheet1.xml missing {expected:?}: {sheet1}"
        );
    }
    let sheet2 = zip_part(&mut archive, "xl/worksheets/sheet2.xml");
    assert!(
        sheet2.contains("<row r=\"1\" ht=\"24\" customHeight=\"1\">")
            && sheet2.contains("<c r=\"A1\" s=\"2\""),
        "1_일정_노트 row 1 header must be styled: {sheet2}"
    );
    let sheet3 = zip_part(&mut archive, "xl/worksheets/sheet3.xml");
    assert!(
        sheet3.contains("<row r=\"1\" ht=\"24\" customHeight=\"1\">")
            && sheet3.contains("<c r=\"A1\" s=\"2\"")
            && sheet3.contains("<c r=\"A10\" s=\"2\"")
            && sheet3.contains("<c r=\"A12\" s=\"2\""),
        "2_경비_정산 section headers must be styled: {sheet3}"
    );
}
