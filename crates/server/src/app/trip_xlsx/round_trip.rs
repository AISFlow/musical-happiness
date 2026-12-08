//! A trip written as a workbook and read again is the same trip: the cells of both
//! sheets, the notes' lines, the amounts to the minor unit, and the texts a spreadsheet
//! would read as formulas.

use std::collections::BTreeMap;
use std::io::{Cursor, Read as _};

use fvoci_model::{
    Body, TripExpense, TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode, TripList,
    TripNote, TripSectionKind, TripTraveler, note_field_map,
};
use serde_json::{Value, json};

use super::ooxml::ParsedSheet;
use super::tests::parse;
use super::writer::{Cell, GUIDE_SHEET, Sheet, write_workbook};
use super::*;

fn note(section: TripSectionKind, day: Option<&str>, title: &str, content: Value) -> TripNote {
    TripNote::from(Block {
        id: fvoci_model::new_id(),
        title: title.to_owned(),
        fields: note_field_map(section, day),
        body: Some(Body::from_stored({
            let mut doc = json!({ "type": "doc" });
            doc["content"] = content;
            doc
        })),
        ..Block::default()
    })
}

fn paragraph(content: Value) -> Value {
    let mut node = json!({ "type": "paragraph" });
    node["content"] = content;
    node
}

fn trip() -> (
    Vec<TripNote>,
    TripSettings,
    Vec<TripTraveler>,
    Vec<TripExpense>,
) {
    let notes = vec![
        note(
            TripSectionKind::Overview,
            None,
            "개요 · 예약 · 준비",
            json!([
                { "type": "taskList", "content": [
                    { "type": "taskItem", "attrs": { "checked": true }, "content": [paragraph(json!([{ "type": "text", "text": "항공권 예약" }]))] },
                    { "type": "taskItem", "attrs": { "checked": false }, "content": [paragraph(json!([{ "type": "text", "text": "=SUM(A1)" }]))] },
                ]},
            ]),
        ),
        note(
            TripSectionKind::Day,
            Some("2026-07-10"),
            "Day 1",
            json!([
                paragraph(json!([
                    { "type": "text", "text": "09:00 " },
                    { "type": "text", "text": "Senso-ji", "marks": [{ "type": "link", "attrs": { "href": "https://maps.google.com/?q=35.7148,139.7967" } }] },
                ])),
                paragraph(json!([
                    { "type": "text", "text": "12:30 Tokyo Tower " },
                    { "type": "text", "text": "35.6586, 139.7454", "marks": [{ "type": "code" }] },
                    { "type": "text", "text": " — " },
                    { "type": "text", "text": "-2 floors, @top", "marks": [{ "type": "italic" }] },
                ])),
                paragraph(json!([{ "type": "text", "text": "+ dinner somewhere" }])),
            ]),
        ),
        note(TripSectionKind::PlanB, None, "후보 (Plan B)", json!([])),
    ];
    let settings = TripSettings {
        start_date: Some("2026-07-10".to_owned()),
        end_date: Some("2026-07-12".to_owned()),
        home_currency: "KRW".to_owned(),
        default_trip_currency: "JPY".to_owned(),
        exchange_rates: BTreeMap::from([("JPY".to_owned(), 9.1), ("USD".to_owned(), 1380.25)]),
        budget_home_minor: Some(1_500_000),
        ..TripSettings::default()
    };
    let traveler = |id: &str, name: &str| TripTraveler {
        id: id.to_owned(),
        name: name.to_owned(),
        role: "planner".to_owned(),
        active_from: Some("2026-07-10".to_owned()),
        ..TripTraveler::default()
    };
    let (alice, bob) = (fvoci_model::new_id(), fvoci_model::new_id());
    let travelers = vec![traveler(&alice, "Alice"), traveler(&bob, "Bob")];
    let split = |id: &str, share_minor| TripExpenseSplit {
        traveler_id: id.to_owned(),
        share_minor,
        weight: 1,
    };
    let expenses = vec![
        TripExpense {
            id: fvoci_model::new_id(),
            expense_date: "2026-07-10".to_owned(),
            category: TripExpenseCategory::Food,
            title: "Ramen".to_owned(),
            paid_by_traveler_id: Some(alice.clone()),
            amount_minor: 3_000,
            currency: "JPY".to_owned(),
            split_mode: TripExpenseSplitMode::EqualSelected,
            splits: vec![split(&alice, 0), split(&bob, 0)],
            notes: "=cmd|' /C calc'!A0".to_owned(),
            ..TripExpense::default()
        },
        TripExpense {
            id: fvoci_model::new_id(),
            expense_date: "2026-07-11".to_owned(),
            category: TripExpenseCategory::Lodging,
            title: "Hotel".to_owned(),
            paid_by_traveler_id: Some(bob.clone()),
            amount_minor: 12_345,
            currency: "USD".to_owned(),
            split_mode: TripExpenseSplitMode::ExactAmounts,
            splits: vec![split(&alice, 10_000), split(&bob, 2_345)],
            ..TripExpense::default()
        },
    ];
    (notes, settings, travelers, expenses)
}

/// The sheets of `bytes`, as the importer reads them.
fn sheets_of(bytes: &[u8]) -> Workbook {
    read_workbook_sheets(bytes, |_| true).expect("a workbook")
}

/// What a sheet's cells hold, in rows, trailing empty cells left out.
fn texts(sheet: &ParsedSheet) -> Vec<Vec<String>> {
    sheet
        .rows
        .iter()
        .map(|row| {
            let mut cells: Vec<String> = row.iter().map(|cell| cell.text.to_string()).collect();
            while cells.last().is_some_and(String::is_empty) {
                cells.pop();
            }
            cells
        })
        .filter(|row| !row.is_empty())
        .collect()
}

/// The notes a bundle would store, as the trip reads them back.
fn stored_notes(bundle: &TripImportBundle) -> Vec<TripNote> {
    bundle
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
        .collect()
}

#[test]
fn a_trip_read_from_its_workbook_writes_the_same_workbook() {
    let (notes, settings, travelers, expenses) = trip();
    let first = workbook_of(
        note_rows::export_rows(&notes),
        money_rows::export_rows("Tokyo", &settings, &travelers, &expenses),
    )
    .expect("written");
    let parsed = parse_workbook(
        &first,
        "x",
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::Over,
    )
    .expect("read");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.title, "Tokyo");
    assert_eq!(parsed.bundle.notes.len(), 3);
    assert_eq!(parsed.lines, 5, "two checks and three lines");
    let bundle = &parsed.bundle;
    assert_eq!(bundle.settings.exchange_rates, settings.exchange_rates);
    assert_eq!(bundle.settings.budget_home_minor, Some(1_500_000));
    assert_eq!(bundle.expenses[1].amount_minor, 12_345, "exact cents");
    assert_eq!(bundle.expenses[1].splits[1].share_minor, 2_345);
    assert_eq!(
        bundle.expenses[0].notes, "=cmd|' /C calc'!A0",
        "unescaped back"
    );
    assert_eq!(
        bundle.expenses[0].paid_by_traveler_id.as_deref(),
        Some(bundle.travelers[0].id.as_str())
    );
    let second = workbook_of(
        note_rows::export_rows(&stored_notes(bundle)),
        money_rows::export_rows(
            &bundle.title,
            &bundle.settings,
            &bundle.travelers,
            &bundle.expenses,
        ),
    )
    .expect("written again");
    let (a, b) = (sheets_of(&first), sheets_of(&second));
    for (one, two) in a.sheets.iter().zip(&b.sheets) {
        assert_eq!(texts(one), texts(two), "sheet {}", one.name);
    }
    let body = stored_notes(bundle)[1].body.clone().expect("a body");
    assert_eq!(
        body.document()["content"][1]["content"][1]["marks"][0]["type"],
        "code"
    );
    let places = fvoci_model::extract_trip_note_places(&stored_notes(bundle));
    assert_eq!(places.places.len(), 2, "the link and the coordinates");
}

#[test]
fn a_formula_is_written_as_text_after_an_apostrophe() {
    let (notes, settings, travelers, expenses) = trip();
    let bytes = workbook_of(
        note_rows::export_rows(&notes),
        money_rows::export_rows(
            "=HYPERLINK(\"http://evil\")",
            &settings,
            &travelers,
            &expenses,
        ),
    )
    .expect("written");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a zip");
    let mut xml = String::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("an entry");
        entry.read_to_string(&mut xml).expect("text");
    }
    assert!(!xml.contains("<f>"), "no formula is written");
    for escaped in [
        "'=SUM(A1)",
        "'=cmd|",
        "'+ dinner",
        "'-2 floors",
        "'=HYPERLINK(",
    ] {
        assert!(xml.contains(escaped), "{escaped} in {xml}");
    }
    assert!(xml.contains("t=\"inlineStr\""), "every text is a string");
}

#[test]
fn the_template_reads_as_a_trip_of_the_starter_notes() {
    let bytes = trip_template_xlsx().expect("template");
    let book = sheets_of(&bytes);
    let names: Vec<&str> = book
        .sheets
        .iter()
        .map(|sheet| sheet.name.as_str())
        .collect();
    assert_eq!(names, ["00_안내", "1_일정_노트", "2_경비_정산"]);
    assert_eq!(texts(&book.sheets[1])[0], note_rows::HEADER);
    let parsed = parse(&bytes).expect("read");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let sections: Vec<_> = parsed
        .bundle
        .notes
        .iter()
        .map(|note| note.section_kind)
        .collect();
    assert_eq!(
        sections,
        [
            TripSectionKind::Overview,
            TripSectionKind::Day,
            TripSectionKind::PlanB
        ]
    );
    assert_eq!(parsed.lines, 5, "the checklist and the sample line");
}

#[test]
fn rows_go_through_the_api_checks_with_bounded_warnings() {
    let long = "t".repeat(fvoci_model::BLOCK_TITLE_MAX_CHARS + 1);
    let mut rows: Vec<Vec<Cell>> = vec![note_rows::HEADER.iter().map(|h| Cell::text(*h)).collect()];
    rows.push(vec![Cell::Empty, Cell::text("08:00"), Cell::text("orphan")]);
    rows.push(vec![
        Cell::text("2026-13-40"),
        Cell::Empty,
        Cell::text("bad day"),
    ]);
    rows.push(vec![Cell::text("개요"), Cell::Empty, Cell::text(long)]);
    rows.push(vec![
        Cell::Empty,
        Cell::Empty,
        Cell::text("under a refused note"),
    ]);
    for day in 0..210 {
        rows.push(vec![
            Cell::text("Day"),
            Cell::Empty,
            Cell::text(format!("Day {day}")),
        ]);
    }
    let mut money = money_rows::export_rows("T", &TripSettings::default(), &[], &[]);
    money.push(vec![
        Cell::text("2026-07-10"),
        Cell::text("Taxi"),
        Cell::text("교통"),
        Cell::text("Nobody"),
        Cell::Number("12.5".to_owned()),
        Cell::text("USD"),
        Cell::text("균등"),
        Cell::text("Ghost"),
    ]);
    let bytes = workbook_of(rows, money).expect("written");
    let parsed = parse(&bytes).expect("read");
    let notes = &parsed.bundle.notes;
    assert_eq!(
        notes.len(),
        TripList::Notes.max_rows(),
        "no more notes than a trip holds"
    );
    assert_eq!(
        notes[0].title, "bad day",
        "a day that is no date is a day without one"
    );
    assert_eq!(notes[0].day_date, None);
    assert!(
        parsed.bundle.expenses.is_empty(),
        "a split of nobody is refused"
    );
    let warnings = parsed.warnings.join("\n");
    for said in [
        "row 2: skipped (no note above it)",
        "row 4: skipped",
        "notes: only the first 200",
        "no traveler \"Nobody\" paid",
        "skipped (no traveler \"Ghost\")",
    ] {
        assert!(warnings.contains(said), "{said} in {warnings}");
    }
}

#[test]
fn a_workbook_without_both_sheets_is_written_over_no_trip() {
    let bytes = workbook_of(Vec::new(), Vec::new()).expect("written");
    let only_guide = write_workbook(&[Sheet {
        name: GUIDE_SHEET.to_owned(),
        widths: Vec::new(),
        rows: Vec::new(),
    }])
    .expect("written");
    let refused = parse_workbook(
        &only_guide,
        "x",
        TripSettings::default(),
        TripSeedLanguage::English,
        Reading::Over,
    );
    assert_eq!(refused.err().map(|e| e.status()), Some(422));
    let new = parse_workbook(
        &only_guide,
        "x",
        TripSettings::default(),
        TripSeedLanguage::English,
        Reading::New,
    )
    .expect("a new trip takes the starter notes");
    assert_eq!(new.bundle.notes.len(), 3);
    assert_eq!(new.bundle.notes[0].title, "Overview · bookings · prep");
    assert!(parse(&bytes).is_ok(), "empty sheets are a trip of nothing");
}
