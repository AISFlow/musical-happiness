//! The workbook's cases: what a workbook becomes, what it is refused or warned for,
//! and that a trip written and read again is the same trip.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::{SimpleFileOptions, ZipWriter};

use super::*;

fn build_test_xlsx(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (name, body) in entries {
            zw.start_file(*name, opts).expect("start entry");
            zw.write_all(body).expect("write entry");
        }
        zw.finish().expect("finish zip");
    }
    cursor.into_inner()
}

/// A workbook of `sheets` (name, worksheet XML) and the shared strings `shared`.
fn workbook(sheets: &[(&str, String)], shared: &str) -> Vec<u8> {
    let mut book = String::from("<workbook><sheets>");
    let mut rels = String::from("<Relationships>");
    for (i, (name, _)) in sheets.iter().enumerate() {
        let n = i + 1;
        write!(
            book,
            "<sheet name=\"{name}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"
        )
        .expect("a String takes it");
        write!(
            rels,
            "<Relationship Id=\"rId{n}\" Target=\"worksheets/sheet{n}.xml\"/>"
        )
        .expect("a String takes it");
    }
    book.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");
    let paths: Vec<String> = (1..=sheets.len())
        .map(|n| format!("xl/worksheets/sheet{n}.xml"))
        .collect();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("xl/workbook.xml", book.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/sharedStrings.xml", shared.as_bytes()),
    ];
    for (path, (_, xml)) in paths.iter().zip(sheets) {
        entries.push((path.as_str(), xml.as_bytes()));
    }
    build_test_xlsx(&entries)
}

/// A worksheet whose rows are the inline-string cells of `rows`.
fn inline_sheet(rows: &[&[&str]]) -> String {
    let mut xml = String::from("<worksheet><sheetData>");
    for (r, cells) in rows.iter().enumerate() {
        write!(xml, "<row r=\"{}\">", r + 1).expect("a String takes it");
        for cell in *cells {
            write!(xml, "<c t=\"inlineStr\"><is><t>{cell}</t></is></c>")
                .expect("a String takes it");
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

/// A worksheet of `rows` rows of 64 cells, each showing shared string 0.
fn shared_bomb_sheet(rows: usize) -> String {
    let row: String = "<c t=\"s\"><v>0</v></c>".repeat(64);
    let mut xml = String::from("<worksheet><sheetData>");
    for r in 0..rows {
        write!(xml, "<row r=\"{}\">{row}</row>", r + 1).expect("a String takes it");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

pub(super) fn parse(bytes: &[u8]) -> Result<ParsedWorkbook, AppError> {
    parse_workbook(
        bytes,
        "Fallback",
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::New,
    )
}

#[test]
fn rejects_invalid_or_zip_bomb_payload_with_422() {
    let bad = parse(b"not a zip");
    assert_eq!(bad.err().map(|e| e.status()), Some(422), "non-zip 422");

    let huge = vec![b' '; 40 * 1024 * 1024];
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("xl/workbook.xml", opts).expect("wb");
        zw.write_all(b"<workbook><sheets><sheet name=\"S1\" r:id=\"rId1\"/></sheets></workbook>")
            .expect("wb");
        zw.start_file("xl/sharedStrings.xml", opts).expect("ss");
        zw.write_all(&huge).expect("huge");
        zw.finish().expect("finish");
    }
    let bomb = parse(&cursor.into_inner());
    assert_eq!(bomb.err().map(|e| e.status()), Some(422), "zip bomb 422");
}

#[test]
fn one_long_shared_string_shown_by_many_cells_is_refused_not_copied() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "가".repeat(30_000));
    let bytes = workbook(&[("일정", shared_bomb_sheet(200))], &shared);
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "12,800 cells of 90 KB each go past the budget"
    );
}

#[test]
fn a_shared_string_table_of_millions_of_empty_entries_is_refused() {
    // 6.6 million `<si/>`: 33 MB of XML, under the 32 MiB the archive may decompress to,
    // which held one slot each would cost hundreds of MiB.
    let mut shared = String::with_capacity(6_600_000 * 5 + 16);
    shared.push_str("<sst>");
    for _ in 0..6_600_000 {
        shared.push_str("<si/>");
    }
    shared.push_str("</sst>");
    let book =
        r#"<workbook><sheets><sheet name="일정" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let sheet = inline_sheet(&[&["날짜", "제목"]]);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        // The best level: at the default level the backend of `flate2` decides how
        // small 33 MB of repetition gets (miniz_oxide 48 KB, zlib-rs 160 KB).
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(9));
        for (name, body) in [
            ("xl/workbook.xml", book.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/sharedStrings.xml", shared.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ] {
            zw.start_file(name, opts).expect("start entry");
            zw.write_all(body).expect("write entry");
        }
        zw.finish().expect("finish zip");
    }
    drop(shared);
    let bytes = cursor.into_inner();
    assert!(
        bytes.len() < 64 * 1024,
        "a small upload: {} bytes",
        bytes.len()
    );
    let refused = parse(&bytes).err().expect("refused");
    assert_eq!(refused.status(), 422, "unprocessable");
    assert_eq!(
        refused.body().detail,
        "xlsx cells exceed the safe size limit",
        "refused by the budget, not by the decompression cap"
    );
}

#[test]
fn a_cell_longer_than_excel_allows_is_refused() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "x".repeat(32_768));
    let bytes = workbook(&[("일정", shared_bomb_sheet(1))], &shared);
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "shared string"
    );

    let title = "x".repeat(50_000);
    let sheet = inline_sheet(&[&["날짜", "제목"], &["2026-08-01", &title]]);
    let bytes = workbook(&[("일정", sheet)], "<sst/>");
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "50k-char title"
    );
}

#[test]
fn a_sheet_the_importer_does_not_read_is_not_parsed() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "가".repeat(30_000));
    let bytes = workbook(&[("Scratch", shared_bomb_sheet(200))], &shared);
    let parsed = parse(&bytes).expect("the unread sheet costs nothing");
    assert_eq!(
        parsed.warnings,
        ["skipped unrecognized sheet: Scratch"],
        "named, not parsed"
    );
}

#[test]
fn more_than_64_sheets_are_refused() {
    let sheets: Vec<(String, String)> = (0..65)
        .map(|i| (format!("S{i}"), inline_sheet(&[&["x"]])))
        .collect();
    let refs: Vec<(&str, String)> = sheets
        .iter()
        .map(|(name, xml)| (name.as_str(), xml.clone()))
        .collect();
    let bytes = workbook(&refs, "<sst/>");
    assert_eq!(
        parse(&bytes).err().map(|e| e.status()),
        Some(422),
        "65 sheets"
    );
}

#[test]
fn commas_duplicate_travelers_clocks_and_currencies_round_trip() {
    use fvoci_model::{
        Body, TripExpense, TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode, TripNote,
        TripSectionKind, TripTraveler, note_field_map,
    };
    use serde_json::json;

    let (t1, t2, t3, t4) = (
        fvoci_model::new_id(),
        fvoci_model::new_id(),
        fvoci_model::new_id(),
        fvoci_model::new_id(),
    );
    let travelers = vec![
        TripTraveler {
            id: t1.clone(),
            name: "Kim, Min".to_owned(),
            ..TripTraveler::default()
        },
        TripTraveler {
            id: t2.clone(),
            name: "Alex".to_owned(),
            ..TripTraveler::default()
        },
        TripTraveler {
            id: t3.clone(),
            name: "Alex".to_owned(),
            ..TripTraveler::default()
        },
        TripTraveler {
            id: t4.clone(),
            name: "alex".to_owned(),
            ..TripTraveler::default()
        },
    ];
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
            title: "Comma split".to_owned(),
            paid_by_traveler_id: Some(t1.clone()),
            amount_minor: 1_000,
            currency: "USDT".to_owned(),
            split_mode: TripExpenseSplitMode::EqualSelected,
            splits: vec![split(&t1, 0)],
            ..TripExpense::default()
        },
        TripExpense {
            id: fvoci_model::new_id(),
            expense_date: "2026-07-10".to_owned(),
            category: TripExpenseCategory::Food,
            title: "Duplicate travelers".to_owned(),
            paid_by_traveler_id: Some(t3.clone()),
            amount_minor: 1_000,
            currency: "USD".to_owned(),
            split_mode: TripExpenseSplitMode::ExactAmounts,
            splits: vec![split(&t2, 300), split(&t3, 500), split(&t4, 200)],
            ..TripExpense::default()
        },
    ];
    let notes = vec![TripNote::from(Block {
        id: fvoci_model::new_id(),
        title: "Day 1".to_owned(),
        fields: note_field_map(TripSectionKind::Day, Some("2026-07-10")),
        body: Some(Body::from_stored(json!({
            "type": "doc",
            "content": [
                { "type": "paragraph", "content": [{ "type": "text", "text": "25:99 ratio note" }] }
            ]
        }))),
        ..Block::default()
    })];
    let bytes = workbook_of(
        note_rows::export_rows(&notes),
        money_rows::export_rows("Round", &TripSettings::default(), &travelers, &expenses),
    )
    .expect("written");
    let parsed = parse(&bytes).expect("parsed");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.expenses.len(), 2, "both expenses kept");
    assert_eq!(
        parsed.bundle.expenses[0].currency, "USDT",
        "4-char currency"
    );
    assert_eq!(
        parsed.bundle.expenses[1].splits.len(),
        3,
        "distinct travelers"
    );
    assert_eq!(
        parsed.bundle.notes[0].body.as_ref().expect("body").text(),
        "25:99 ratio note",
        "invalid clock kept verbatim"
    );
}

#[test]
fn exports_over_5000_rows_round_trip_cleanly() {
    use fvoci_model::TripExpense;

    let many: Vec<TripExpense> = (0..5_000)
        .map(|i| TripExpense {
            id: fvoci_model::new_id(),
            expense_date: "2026-07-10".to_owned(),
            title: format!("Item {i}"),
            amount_minor: 100,
            currency: "KRW".to_owned(),
            ..TripExpense::default()
        })
        .collect();
    let big = workbook_of(
        Vec::new(),
        money_rows::export_rows("Big", &TripSettings::default(), &[], &many),
    )
    .expect("big workbook");
    let big_parsed = parse(&big).expect("5000+ rows accepted");
    assert_eq!(big_parsed.bundle.expenses.len(), 5_000);
}

fn over(bytes: &[u8], trip: TripSettings) -> Result<ParsedWorkbook, AppError> {
    parse_workbook(bytes, "T", trip, TripSeedLanguage::Korean, Reading::Over)
}

#[test]
fn a_day_without_a_title_is_left_for_the_reader_s_language_to_name() {
    use fvoci_model::TripSectionKind;

    let notes = inline_sheet(&[
        &["구분/날짜", "시각", "장소 또는 내용"],
        &["2026-07-01", "", ""],
        &["Day", "", ""],
        &["개요", "", ""],
    ]);
    let bytes = workbook(&[("1_일정_노트", notes)], "<sst/>");
    let parsed = parse(&bytes).expect("read");
    let titles: Vec<_> = parsed
        .bundle
        .notes
        .iter()
        .map(|note| (note.section_kind, note.title.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            (TripSectionKind::Day, ""),
            (TripSectionKind::Day, ""),
            (TripSectionKind::Overview, "개요"),
        ]
    );
}

#[test]
fn infer_dates_never_inverts_and_a_blank_row_clears_a_setting() {
    let notes = inline_sheet(&[
        &["구분/날짜", "시각", "장소 또는 내용"],
        &["2026-07-01", "", "Day 1"],
        &["2026-07-03", "", "Day 2"],
    ]);
    let money = inline_sheet(&[
        &["여행 설정", "값"],
        &["시작일", "2026-08-01"],
        &["종료일", ""],
        &["환율", ""],
        &["예산", ""],
    ]);
    let bytes = workbook(&[("1_일정_노트", notes), ("2_경비_정산", money)], "<sst/>");
    let existing = TripSettings {
        start_date: Some("2026-07-01".to_owned()),
        end_date: Some("2026-07-05".to_owned()),
        budget_home_minor: Some(100_000),
        exchange_rates: std::collections::BTreeMap::from([("USD".to_owned(), 1380.0)]),
        ..TripSettings::default()
    };
    let update = over(&bytes, existing).expect("over").bundle.settings_update;
    assert_eq!(update.start_date, Some(Some("2026-08-01".to_owned())));
    assert_eq!(
        update.end_date,
        Some(None),
        "cleared, not inferred before the start"
    );
    assert_eq!(update.budget_home_minor, Some(None));
    assert_eq!(
        update.exchange_rates,
        Some(std::collections::BTreeMap::new())
    );
    assert_eq!(update.home_currency, None, "no row, no word of it");

    // New import also refuses to infer end_date < start_date.
    let fresh = parse(&bytes).expect("new");
    assert_eq!(
        fresh.bundle.settings.start_date.as_deref(),
        Some("2026-08-01")
    );
    assert_eq!(
        fresh.bundle.settings.end_date, None,
        "infer_dates never inverts"
    );
}

#[test]
fn a_workbook_says_of_a_trip_s_settings_only_what_its_rows_say() {
    let notes = inline_sheet(&[
        &["구분/날짜", "시각", "장소 또는 내용"],
        &["2026-07-01", "", "Day 1"],
        &["2026-07-03", "", "Day 2"],
    ]);
    let trip = TripSettings {
        home_currency: "USD".to_owned(),
        budget_home_minor: Some(9_900),
        exchange_rates: std::collections::BTreeMap::from([("JPY".to_owned(), 0.0068)]),
        ..TripSettings::default()
    };
    // No budget, rate nor date row: what the trip has of them stays; the notes' days are
    // its dates where it says none.
    let money = inline_sheet(&[&["여행 설정", "값"], &["여행 통화", "JPY"]]);
    let bytes = workbook(
        &[("1_일정_노트", notes.clone()), ("2_경비_정산", money)],
        "<sst/>",
    );
    let update = over(&bytes, trip.clone())
        .expect("over")
        .bundle
        .settings_update;
    assert_eq!(update.budget_home_minor, None);
    assert_eq!(update.exchange_rates, None);
    assert_eq!(update.home_currency, None);
    assert_eq!(update.default_trip_currency.as_deref(), Some("JPY"));
    assert_eq!(update.start_date, Some(Some("2026-07-01".to_owned())));
    assert_eq!(update.end_date, Some(Some("2026-07-03".to_owned())));

    // A budget without a currency is one of the currency it was read in, and says it.
    let money = inline_sheet(&[&["여행 설정", "값"], &["예산", "150.25"]]);
    let bytes = workbook(&[("1_일정_노트", notes), ("2_경비_정산", money)], "<sst/>");
    let update = over(&bytes, trip).expect("over").bundle.settings_update;
    assert_eq!(update.budget_home_minor, Some(Some(15_025)));
    assert_eq!(update.home_currency.as_deref(), Some("USD"));
}

#[test]
fn a_workbook_with_two_sheets_of_one_kind_is_not_written_over_a_trip() {
    let notes = || {
        inline_sheet(&[
            &["구분/날짜", "시각", "장소 또는 내용"],
            &["개요", "", "Overview"],
        ])
    };
    let money = || inline_sheet(&[&["여행 설정", "값"]]);
    for (expected, sheets) in [
        (
            "the workbook has more than one sheet of Notes",
            vec![
                ("1_일정_노트", notes()),
                ("Itinerary_Copy", notes()),
                ("2_경비_정산", money()),
            ],
        ),
        (
            "the workbook has more than one sheet of Money",
            vec![
                ("1_일정_노트", notes()),
                ("2_경비_정산", money()),
                ("Expenses_Copy", money()),
            ],
        ),
    ] {
        let bytes = workbook(&sheets, "<sst/>");
        let refused = over(&bytes, TripSettings::default()).err();
        assert_eq!(
            refused.as_ref().map(AppError::status),
            Some(422),
            "{refused:?}"
        );
        let message = refused.map_or_else(String::new, |err| err.to_string());
        assert_eq!(message, expected);
        for (name, _) in &sheets {
            assert!(!message.contains(name), "sheet name {name:?} in {message}");
        }
        // A new trip is made of the first, as it was.
        assert!(parse(&bytes).is_ok());
    }
}

#[test]
fn a_traveler_named_as_a_header_is_a_traveler() {
    use fvoci_model::{TripExpense, TripExpenseSplit, TripExpenseSplitMode, TripTraveler};

    let names = ["Alex", "Name", "이름", "Traveler"];
    let travelers: Vec<TripTraveler> = names
        .iter()
        .map(|name| TripTraveler {
            id: fvoci_model::new_id(),
            name: (*name).to_owned(),
            ..TripTraveler::default()
        })
        .collect();
    let expenses = vec![TripExpense {
        id: fvoci_model::new_id(),
        expense_date: "2026-07-10".to_owned(),
        title: "Dinner".to_owned(),
        paid_by_traveler_id: Some(travelers[1].id.clone()),
        amount_minor: 3_000,
        currency: "KRW".to_owned(),
        split_mode: TripExpenseSplitMode::EqualSelected,
        splits: travelers
            .iter()
            .map(|traveler| TripExpenseSplit {
                traveler_id: traveler.id.clone(),
                share_minor: 0,
                weight: 1,
            })
            .collect(),
        ..TripExpense::default()
    }];
    let settings = TripSettings::default();
    let bytes = workbook_of(
        Vec::new(),
        money_rows::export_rows("T", &settings, &travelers, &expenses),
    )
    .expect("written");
    let parsed = parse(&bytes).expect("parsed");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let read: Vec<&str> = parsed
        .bundle
        .travelers
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(read, names);
    let expense = &parsed.bundle.expenses[0];
    assert_eq!(
        expense.paid_by_traveler_id.as_ref(),
        Some(&parsed.bundle.travelers[1].id)
    );
    assert_eq!(expense.splits.len(), 4);

    // A header is still a header after the travelers: its other columns say so.
    let money = inline_sheet(&[
        &["동행자", "역할"],
        &["Name", ""],
        &["Name", "역할"],
        &["Alex", ""],
    ]);
    let parsed = parse(&workbook(&[("2_경비_정산", money)], "<sst/>")).expect("parsed");
    let read: Vec<&str> = parsed
        .bundle
        .travelers
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(read, ["Name", "Alex"]);
}

#[test]
fn an_expense_dated_wrong_is_skipped_and_only_an_undated_one_is_of_the_day_before() {
    let money = inline_sheet(&[
        &["날짜", "내역", "분류", "결제자", "금액", "통화"],
        &["2026-07-10", "Breakfast", "", "", "1000", "KRW"],
        &["2026-07-99", "Typo", "", "", "2000", "KRW"],
        &["", "Lunch", "", "", "3000", "KRW"],
        &["tomorrow", "Dinner", "", "", "4000", "KRW"],
    ]);
    let parsed = parse(&workbook(&[("2_경비_정산", money)], "<sst/>")).expect("parsed");
    let read: Vec<(&str, &str)> = parsed
        .bundle
        .expenses
        .iter()
        .map(|e| (e.title.as_str(), e.expense_date.as_str()))
        .collect();
    assert_eq!(read, [("Breakfast", "2026-07-10"), ("Lunch", "2026-07-10")]);
    for (row, text) in [(3, "2026-07-99"), (5, "tomorrow")] {
        let said = format!("row {row}: skipped (invalid date \"{text}\")");
        assert!(
            parsed.warnings.iter().any(|w| w.contains(&said)),
            "{said}: {:?}",
            parsed.warnings
        );
    }
}

#[test]
fn a_name_with_a_semicolon_or_backslash_is_one_name_written_and_read_again() {
    use fvoci_model::{TripExpense, TripExpenseSplit, TripExpenseSplitMode, TripTraveler};

    use super::money_values::{detail_name, split_equal_tokens};

    assert_eq!(detail_name(r"A\B;C"), r"A\\B\;C");
    let none = |_: &str| false;
    assert_eq!(
        split_equal_tokens(r"Kim\; Min; Lee", none),
        ["Kim; Min", "Lee"]
    );
    assert_eq!(split_equal_tokens("A; B", none), ["A", "B"]);
    assert_eq!(split_equal_tokens(r"A\B; C\\D", none), [r"A\B", r"C\D"]);
    assert_eq!(split_equal_tokens("A, B", none), ["A", "B"]);
    assert_eq!(
        split_equal_tokens("Kim, Min", |name| name == "Kim, Min"),
        ["Kim, Min"]
    );

    let names = ["Kim; Min", r"A\B", "Lee", r"x\;y"];
    let travelers: Vec<TripTraveler> = names
        .iter()
        .map(|name| TripTraveler {
            id: fvoci_model::new_id(),
            name: (*name).to_owned(),
            ..TripTraveler::default()
        })
        .collect();
    let split = |at: usize, share_minor| TripExpenseSplit {
        traveler_id: travelers[at].id.clone(),
        share_minor,
        weight: 1,
    };
    let expense = |title: &str, split_mode, splits| TripExpense {
        id: fvoci_model::new_id(),
        expense_date: "2026-07-10".to_owned(),
        title: title.to_owned(),
        amount_minor: 1_000,
        currency: "USD".to_owned(),
        split_mode,
        splits,
        ..TripExpense::default()
    };
    let expenses = vec![
        expense(
            "Equal",
            TripExpenseSplitMode::EqualSelected,
            vec![split(0, 0), split(1, 0), split(3, 0)],
        ),
        expense(
            "Alone",
            TripExpenseSplitMode::EqualSelected,
            vec![split(0, 0)],
        ),
        expense(
            "Exact",
            TripExpenseSplitMode::ExactAmounts,
            vec![split(0, 600), split(2, 400)],
        ),
    ];
    let settings = TripSettings::default();
    let bytes = workbook_of(
        Vec::new(),
        money_rows::export_rows("T", &settings, &travelers, &expenses),
    )
    .expect("written");
    let parsed = parse(&bytes).expect("parsed");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let name_of = |id: &str| {
        let at = parsed.bundle.travelers.iter().position(|t| t.id == id);
        at.map(|at| names[at])
    };
    let read: Vec<Vec<(Option<&str>, i64)>> = parsed
        .bundle
        .expenses
        .iter()
        .map(|e| {
            e.splits
                .iter()
                .map(|s| (name_of(&s.traveler_id), s.share_minor))
                .collect()
        })
        .collect();
    let travelers_of = |at: usize| read[at].iter().map(|(name, _)| *name).collect::<Vec<_>>();
    assert_eq!(
        travelers_of(0),
        [Some(names[0]), Some(names[1]), Some(names[3])]
    );
    assert_eq!(travelers_of(1), [Some(names[0])]);
    assert_eq!(read[2], [(Some(names[0]), 600), (Some(names[2]), 400)]);
}

#[test]
fn a_note_whose_lines_cannot_be_its_body_is_not_written_over_a_trip() {
    use self::writer::Cell;

    let line = "가".repeat(30_000);
    let mut rows: Vec<Vec<Cell>> = vec![
        note_rows::HEADER
            .iter()
            .map(|title| Cell::text(*title))
            .collect(),
        vec![Cell::text("2026-07-10"), Cell::Empty, Cell::text("Day 1")],
    ];
    rows.extend((0..100).map(|_| vec![Cell::Empty, Cell::Empty, Cell::text(line.as_str())]));
    let settings = TripSettings::default();
    let bytes =
        workbook_of(rows, money_rows::export_rows("T", &settings, &[], &[])).expect("written");
    // A new trip has the note without the lines, and is told so.
    let fresh = parse(&bytes).expect("new");
    assert_eq!(fresh.bundle.notes.len(), 1, "{:?}", fresh.warnings);
    assert!(fresh.bundle.notes[0].body.is_none());
    assert!(
        fresh.warnings.iter().any(|w| w.contains("lines skipped")),
        "{:?}",
        fresh.warnings
    );
    let refused = over(&bytes, settings).err();
    assert_eq!(
        refused.as_ref().map(AppError::status),
        Some(422),
        "{refused:?}"
    );
}

#[test]
fn huge_column_ref_and_omitted_ref_followup_do_not_overflow_or_clobber_column_a() {
    let sheet_xml = concat!(
        "<worksheet><sheetData>",
        "<row r=\"1\">",
        "<c r=\"A1\" t=\"inlineStr\"><is><t>2026-05-01</t></is></c>",
        "<c r=\"B1\" t=\"inlineStr\"><is><t>도쿄역</t></is></c>",
        "<c r=\"GKGWBYLWRXTLPO1\" t=\"inlineStr\"><is><t>huge-col</t></is></c>",
        "<c t=\"inlineStr\"><is><t>omitted-after-huge-1</t></is></c>",
        "<c t=\"inlineStr\"><is><t>omitted-after-huge-2</t></is></c>",
        "</row>",
        "<row r=\"2\">",
        "<c r=\"A2\" t=\"inlineStr\"><is><t>preserved-row-2</t></is></c>",
        "<c r=\"ZZZZZZZZZZZZZZZZZZZ2\" t=\"inlineStr\"><is><t>beyond-u64</t></is></c>",
        "<c t=\"inlineStr\"><is><t>omitted-after-beyond</t></is></c>",
        "</row>",
        "</sheetData></worksheet>"
    );
    let bytes = workbook(&[("일정", sheet_xml.to_owned())], "<sst/>");
    let book = ooxml::read_workbook_sheets(&bytes, |_| true)
        .expect("huge column refs must skip cleanly without panic or overflow");
    assert_eq!(book.sheets.len(), 1);
    let rows = &book.sheets[0].rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].len(), 2, "out-of-range cells must be skipped");
    assert_eq!(
        rows[0][0].text.as_ref(),
        "2026-05-01",
        "column A must not be overwritten by wrapped auto_col"
    );
    assert_eq!(rows[0][1].text.as_ref(), "도쿄역");
    assert_eq!(rows[1].len(), 1);
    assert_eq!(rows[1][0].text.as_ref(), "preserved-row-2");
}

#[test]
fn crafted_zip64_eocd_inflated_entry_count_is_rejected_with_422_before_open() {
    let bomb = crate::file_text::zip_guard::tests::build_crafted_zip64_inflated_eocd(500_000);
    let Err(err) = parse(&bomb) else {
        panic!("inflated Zip64 EOCD must fail before ZipArchive::new");
    };
    assert_eq!(err.status(), 422, "{err:?}");
    assert!(
        err.to_string().contains("entry count"),
        "expected entry-count error before open, got: {err}"
    );
}
