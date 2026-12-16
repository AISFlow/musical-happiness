//! Blank-cell and human-placeholder (`-`, `—`, `–`, `N/A`, `해당없음`) handling across
//! both workbook sheets (`1_일정_노트` and `2_경비_정산`) and the `00_안내` guide sheet.

use std::collections::BTreeMap;

use fvoci_model::{
    TRIP_MAX_TITLE_CHARS, TripExpenseCategory, TripExpenseSplitMode, TripSeedLanguage, TripSettings,
};

use super::ooxml::read_workbook_sheets;
use super::writer::Cell;
use super::{Reading, money_rows, note_rows, parse_workbook, trip_template_xlsx, workbook_of};

fn row(values: &[&str]) -> Vec<Cell> {
    values.iter().map(|v| Cell::text(*v)).collect()
}

fn rows(data: &[&[&str]]) -> Vec<Vec<Cell>> {
    data.iter().map(|r| row(r)).collect()
}

fn parse_new(notes: &[&[&str]], money: &[&[&str]], fallback_title: &str) -> super::ParsedWorkbook {
    let bytes = workbook_of(rows(notes), rows(money)).expect("workbook");
    parse_workbook(
        &bytes,
        fallback_title,
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::New,
    )
    .expect("parsed")
}

#[test]
fn blank_trip_dates_and_first_expense_infer_from_dated_notes_and_trip_currency() {
    let notes: &[&[&str]] = &[
        &note_rows::HEADER,
        &["2026-07-10", "", "Day 1"],
        &["", "09:00", "Senso-ji", "35.7148, 139.7967", "", ""],
        &["2026-07-11", "", "Day 2"],
        &["", "10:00", "Ueno Park", "", "", ""],
    ];
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["여행 이름", ""],
        &["시작일", ""],
        &["종료일", ""],
        &["기준 통화", "KRW"],
        &["여행 통화", "JPY"],
        &["환율", ""],
        &["예산(기준 통화)", ""],
        &["동행자", "역할", "합류일", "종료일"],
        &["Alice", "", "", ""],
        &money_rows::EXPENSE_HEADER,
        &["", "Ramen", "식비", "Alice", "1200", "", "", "", ""],
        &["-", "Coffee", "식비", "-", "500", "-", "-", "-", ""],
    ];
    let parsed = parse_new(notes, money, "");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.title, "", "blank title stays empty");
    assert_eq!(
        parsed.bundle.settings.start_date.as_deref(),
        Some("2026-07-10")
    );
    assert_eq!(
        parsed.bundle.settings.end_date.as_deref(),
        Some("2026-07-11")
    );
    assert_eq!(parsed.bundle.expenses.len(), 2);
    assert_eq!(parsed.bundle.expenses[0].expense_date, "2026-07-10");
    assert_eq!(parsed.bundle.expenses[0].currency, "JPY");
    assert_eq!(parsed.bundle.expenses[0].amount_minor, 1_200);
    assert_eq!(parsed.bundle.expenses[1].expense_date, "2026-07-10");
    assert_eq!(parsed.bundle.expenses[1].currency, "JPY");
    assert_eq!(parsed.bundle.expenses[1].paid_by_traveler_id, None);
    assert_eq!(
        parsed.bundle.expenses[1].split_mode,
        TripExpenseSplitMode::AllActiveOnDate
    );
}

#[test]
fn undated_expense_does_not_infer_inverted_or_explicitly_cleared_start_date() {
    let notes: &[&[&str]] = &[&note_rows::HEADER, &["2026-07-10", "", "Day 1"]];
    let inverted_money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", ""],
        &["종료일", "2026-07-05"],
        &money_rows::EXPENSE_HEADER,
        &["", "Taxi", "교통", "", "1000", "KRW", "", "", ""],
    ];
    let inverted = parse_new(notes, inverted_money, "T");
    assert_eq!(
        inverted.bundle.expenses.len(),
        0,
        "{:?}",
        inverted.bundle.expenses
    );
    assert!(
        inverted
            .warnings
            .iter()
            .any(|w| w.contains("skipped (no date)")),
        "{:?}",
        inverted.warnings
    );

    let over_money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", ""],
        &money_rows::EXPENSE_HEADER,
        &["", "Taxi", "교통", "", "1000", "KRW", "", "", ""],
    ];
    let bytes = workbook_of(rows(notes), rows(over_money)).expect("workbook");
    let existing = TripSettings {
        start_date: Some("2026-07-01".to_owned()),
        ..TripSettings::default()
    };
    let over = parse_workbook(
        &bytes,
        "T",
        existing,
        TripSeedLanguage::Korean,
        Reading::Over,
    )
    .expect("over");
    assert_eq!(over.bundle.settings_update.start_date, Some(None));
    assert_eq!(over.bundle.expenses.len(), 0, "{:?}", over.bundle.expenses);
    assert!(
        over.warnings
            .iter()
            .any(|w| w.contains("skipped (no date)")),
        "{:?}",
        over.warnings
    );
}

#[test]
fn blank_expense_titles_synthesize_sensibly_and_blank_rows_stay_quiet() {
    let long_memo = format!(
        "\n  {}\nsecond line",
        "가".repeat(TRIP_MAX_TITLE_CHARS + 25)
    );
    let notes: &[&[&str]] = &[&note_rows::HEADER, &["2026-07-10", "", "Day 1"]];
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["여행 이름", "Osaka"],
        &["시작일", "2026-07-10"],
        &["동행자", "역할"],
        &["Alice", ""],
        &money_rows::EXPENSE_HEADER,
        &["", "", "식비", "Alice", "12000", "", "", "", ""],
        &[
            "",
            "",
            "",
            "Alice",
            "4500",
            "",
            "",
            "",
            "  \n편의점 간식\n영수증",
        ],
        &["", "", "-", "Alice", "3000", "", "", "", long_memo.as_str()],
        &["", "", "", "", "5000", "", "", "", ""],
        &["", "", "", "Alice", "", "", "", "", ""],
        &["", "", "", "", "", "", "", "", ""],
        &["-", "—", "–", "N/A", "-", "해당없음", "해당 없음", "-", "-"],
    ];
    let parsed = parse_new(notes, money, "");
    let titles: Vec<&str> = parsed
        .bundle
        .expenses
        .iter()
        .map(|e| e.title.as_str())
        .collect();
    assert_eq!(titles.len(), 4, "{:?}", parsed.warnings);
    assert_eq!(titles[0], "식비");
    assert_eq!(
        parsed.bundle.expenses[0].category,
        TripExpenseCategory::Food
    );
    assert_eq!(titles[1], "편의점 간식");
    assert_eq!(
        parsed.bundle.expenses[1].category,
        TripExpenseCategory::Other
    );
    assert_eq!(titles[2].chars().count(), TRIP_MAX_TITLE_CHARS);
    assert!(titles[2].starts_with("가가가"));
    assert_eq!(titles[3], "기타");
    assert_eq!(parsed.bundle.expenses[3].amount_minor, 500_000);
    assert_eq!(parsed.bundle.expenses[3].currency, "USD");
    assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
    assert!(
        parsed.warnings[0].contains("skipped (no title or amount)"),
        "{:?}",
        parsed.warnings
    );
}

#[test]
fn equal_split_with_blank_or_placeholder_detail_falls_back_to_all_active() {
    let notes: &[&[&str]] = &[&note_rows::HEADER, &["2026-07-10", "", "Day 1"]];
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", "2026-07-10"],
        &["동행자", "역할"],
        &["Alice", ""],
        &["Bob", ""],
        &money_rows::EXPENSE_HEADER,
        &[
            "2026-07-10",
            "Lunch",
            "식비",
            "Alice",
            "20000",
            "KRW",
            "균등",
            "",
            "",
        ],
        &[
            "2026-07-10",
            "Cafe",
            "식비",
            "Bob",
            "10000",
            "KRW",
            "균등",
            "-",
            "",
        ],
        &[
            "2026-07-10",
            "Snacks",
            "식비",
            "Alice",
            "5000",
            "KRW",
            "equal",
            "N/A",
            "",
        ],
        &[
            "2026-07-10",
            "Hotel",
            "숙박",
            "Alice",
            "90000",
            "KRW",
            "금액 지정",
            "",
            "",
        ],
        &[
            "2026-07-10",
            "Ticket",
            "입장권",
            "Bob",
            "30000",
            "KRW",
            "금액 지정",
            "-",
            "",
        ],
    ];
    let parsed = parse_new(notes, money, "Split Test");
    assert_eq!(parsed.bundle.expenses.len(), 3);
    for expense in &parsed.bundle.expenses {
        assert_eq!(expense.split_mode, TripExpenseSplitMode::AllActiveOnDate);
        assert_eq!(expense.splits.len(), 0, "{:?}", expense.splits);
    }
    assert_eq!(parsed.warnings.len(), 2, "{:?}", parsed.warnings);
}

#[test]
fn traveler_named_dash_matches_payer_and_split_before_placeholder_fallback() {
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", "2026-07-10"],
        &["동행자", "역할"],
        &["-", "scout"],
        &money_rows::EXPENSE_HEADER,
        &[
            "2026-07-10",
            "Bus",
            "교통",
            "-",
            "3000",
            "KRW",
            "균등",
            "-",
            "",
        ],
    ];
    let parsed = parse_new(&[], money, "Dash Traveler");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.travelers.len(), 1);
    assert_eq!(parsed.bundle.travelers[0].name, "-");
    let bus = &parsed.bundle.expenses[0];
    assert_eq!(
        bus.paid_by_traveler_id.as_deref(),
        Some(parsed.bundle.travelers[0].id.as_str())
    );
    assert_eq!(bus.split_mode, TripExpenseSplitMode::EqualSelected);
    assert_eq!(bus.splits.len(), 1);
}

#[test]
fn traveler_rows_handle_blanks_placeholders_and_invalid_dates() {
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", "2026-07-10"],
        &["동행자", "역할", "합류일", "종료일"],
        &["-", "-", "N/A", "해당없음"],
        &["", "driver", "", ""],
        &["Alice", "-", "-", "N/A"],
        &["Bob", "planner", "not-a-date", "2026-07-15"],
    ];
    let parsed = parse_new(&[], money, "Travelers");
    assert_eq!(parsed.bundle.travelers.len(), 2);
    assert_eq!(parsed.bundle.travelers[0].name, "Alice");
    assert_eq!(parsed.bundle.travelers[0].role, "-");
    assert_eq!(parsed.bundle.travelers[0].active_from, None);
    assert_eq!(parsed.bundle.travelers[0].active_until, None);
    assert_eq!(parsed.bundle.travelers[1].name, "Bob");
    assert_eq!(parsed.bundle.travelers[1].active_from, None);
    assert_eq!(
        parsed.bundle.travelers[1].active_until.as_deref(),
        Some("2026-07-15")
    );
    assert_eq!(parsed.warnings.len(), 2, "{:?}", parsed.warnings);
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("skipped (no traveler name)")),
        "{:?}",
        parsed.warnings
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("invalid traveler date \"not-a-date\"")),
        "{:?}",
        parsed.warnings
    );
}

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
fn settings_placeholders_produce_zero_false_warnings_and_clear_on_replace() {
    let notes: &[&[&str]] = &[&note_rows::HEADER, &["2026-07-10", "", "Day 1"]];
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["여행 이름", "-"],
        &["시작일", "-"],
        &["종료일", "N/A"],
        &["기준 통화", "해당없음"],
        &["여행 통화", "—"],
        &["환율", "-"],
        &["예산(기준 통화)", "해당 없음"],
        &money_rows::EXPENSE_HEADER,
        &[
            "2026-07-10",
            "Water",
            "식비",
            "-",
            "1500",
            "-",
            "-",
            "-",
            "",
        ],
    ];
    let fresh = parse_new(notes, money, "");
    assert!(fresh.warnings.is_empty(), "{:?}", fresh.warnings);
    assert_eq!(fresh.bundle.title, "-", "free-text '-' title is kept");
    assert_eq!(fresh.bundle.settings.home_currency, "KRW");
    assert_eq!(fresh.bundle.settings.default_trip_currency, "USD");
    assert_eq!(fresh.bundle.settings.budget_home_minor, None);
    assert!(
        fresh.bundle.settings.exchange_rates.is_empty(),
        "{:?}",
        fresh.bundle.settings.exchange_rates
    );
    assert_eq!(fresh.bundle.expenses.len(), 1);
    assert_eq!(fresh.bundle.expenses[0].paid_by_traveler_id, None);

    let bytes = workbook_of(rows(notes), rows(money)).expect("workbook");
    let existing = TripSettings {
        start_date: Some("2026-07-01".to_owned()),
        end_date: Some("2026-07-05".to_owned()),
        budget_home_minor: Some(200_000),
        exchange_rates: BTreeMap::from([("JPY".to_owned(), 9.1)]),
        ..TripSettings::default()
    };
    let replaced = parse_workbook(
        &bytes,
        "Existing",
        existing,
        TripSeedLanguage::Korean,
        Reading::Over,
    )
    .expect("over");
    assert!(replaced.warnings.is_empty(), "{:?}", replaced.warnings);
    assert_eq!(replaced.bundle.settings_update.start_date, Some(None));
    assert_eq!(replaced.bundle.settings_update.end_date, Some(None));
    assert_eq!(
        replaced.bundle.settings_update.budget_home_minor,
        Some(None)
    );
    assert_eq!(
        replaced.bundle.settings_update.exchange_rates,
        Some(BTreeMap::new())
    );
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
