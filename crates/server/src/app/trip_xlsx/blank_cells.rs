//! Blank-cell and human-placeholder (`-`, `—`, `–`, `N/A`, `해당없음`) handling across
//! both workbook sheets (`1_일정_노트` and `2_경비_정산`) and the `00_안내` guide sheet.

mod notes;
mod settings;

use fvoci_model::{
    TRIP_MAX_TITLE_CHARS, TripExpense, TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode,
    TripSeedLanguage, TripSettings, TripTraveler, new_id,
};

use super::writer::Cell;
use super::{Reading, money_rows, note_rows, parse_workbook, workbook_of};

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

fn parse_over(
    notes: &[&[&str]],
    money: &[&[&str]],
    fallback_title: &str,
    existing: TripSettings,
) -> super::ParsedWorkbook {
    let bytes = workbook_of(rows(notes), rows(money)).expect("workbook");
    parse_workbook(
        &bytes,
        fallback_title,
        existing,
        TripSeedLanguage::Korean,
        Reading::Over,
    )
    .expect("over")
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
    let existing = TripSettings {
        start_date: Some("2026-07-01".to_owned()),
        ..TripSettings::default()
    };
    let over = parse_over(notes, over_money, "T", existing);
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
        &["not-a-date", "", "식비", "Alice", "2000", "", "", "", ""],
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
    assert_eq!(
        parsed.warnings,
        vec![
            "2_경비_정산 row 7: no title, imported as \"식비\"".to_owned(),
            "2_경비_정산 row 8: no title, imported as \"편의점 간식\"".to_owned(),
            format!("2_경비_정산 row 9: no title, imported as {:?}", titles[2]),
            "2_경비_정산 row 10: no title, imported as \"기타\"".to_owned(),
            "2_경비_정산 row 11: skipped (no title or amount)".to_owned(),
            "2_경비_정산 row 12: skipped (invalid date \"not-a-date\")".to_owned(),
        ]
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
fn traveler_named_dash_with_empty_role_and_dates_round_trips_export_to_import() {
    let dash_id = new_id();
    let travelers = vec![TripTraveler {
        id: dash_id.clone(),
        name: "-".to_owned(),
        role: String::new(),
        active_from: None,
        active_until: None,
        ..TripTraveler::default()
    }];
    let expenses = vec![TripExpense {
        id: new_id(),
        expense_date: "2026-07-10".to_owned(),
        category: TripExpenseCategory::Transport,
        title: "Bus".to_owned(),
        paid_by_traveler_id: Some(dash_id.clone()),
        amount_minor: 3_000,
        currency: "KRW".to_owned(),
        split_mode: TripExpenseSplitMode::EqualSelected,
        splits: vec![TripExpenseSplit {
            traveler_id: dash_id,
            share_minor: 0,
            weight: 1,
        }],
        ..TripExpense::default()
    }];
    let settings = TripSettings {
        start_date: Some("2026-07-10".to_owned()),
        ..TripSettings::default()
    };
    let exported = money_rows::export_rows("Dash Round-Trip", &settings, &travelers, &expenses);
    let bytes = workbook_of(Vec::new(), exported).expect("workbook");
    let parsed = parse_workbook(
        &bytes,
        "",
        TripSettings::default(),
        TripSeedLanguage::Korean,
        Reading::New,
    )
    .expect("parsed");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.bundle.travelers.len(), 1);
    let traveler = &parsed.bundle.travelers[0];
    assert_eq!(traveler.name, "-");
    assert_eq!(traveler.role, "");
    assert_eq!(traveler.active_from, None);
    assert_eq!(traveler.active_until, None);
    assert_eq!(parsed.bundle.expenses.len(), 1);
    let bus = &parsed.bundle.expenses[0];
    assert_eq!(
        bus.paid_by_traveler_id.as_deref(),
        Some(traveler.id.as_str())
    );
    assert_eq!(bus.split_mode, TripExpenseSplitMode::EqualSelected);
    assert_eq!(bus.splits.len(), 1);
    assert_eq!(bus.splits[0].traveler_id, traveler.id);
}

#[test]
fn traveler_rows_handle_blanks_placeholders_and_invalid_dates() {
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["시작일", "2026-07-10"],
        &["동행자", "역할", "합류일", "종료일"],
        &["", "", "", ""],
        &["", "-", "N/A", "해당없음"],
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
