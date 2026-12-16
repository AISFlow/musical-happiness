//! Settings placeholder and exchange-rate row blank-handling tests for `2_경비_정산`.

use std::collections::BTreeMap;

use fvoci_model::TripSettings;

use super::super::{money_rows, note_rows};
use super::{parse_new, parse_over};

#[test]
fn later_blank_exchange_rate_row_preserves_earlier_rates() {
    let notes: &[&[&str]] = &[&note_rows::HEADER, &["2026-07-10", "", "Day 1"]];
    let money: &[&[&str]] = &[
        &["여행 설정", "값"],
        &["환율", "JPY=9.1"],
        &["환율", ""],
        &["환율", "-"],
    ];
    let fresh = parse_new(notes, money, "Rates");
    assert!(fresh.warnings.is_empty(), "{:?}", fresh.warnings);
    assert_eq!(
        fresh.bundle.settings.exchange_rates,
        BTreeMap::from([("JPY".to_owned(), 9.1)])
    );

    let existing = TripSettings {
        exchange_rates: BTreeMap::from([("USD".to_owned(), 1380.0)]),
        ..TripSettings::default()
    };
    let replaced = parse_over(notes, money, "Rates", existing);
    assert!(replaced.warnings.is_empty(), "{:?}", replaced.warnings);
    assert_eq!(
        replaced.bundle.settings_update.exchange_rates,
        Some(BTreeMap::from([("JPY".to_owned(), 9.1)]))
    );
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

    let existing = TripSettings {
        start_date: Some("2026-07-01".to_owned()),
        end_date: Some("2026-07-05".to_owned()),
        budget_home_minor: Some(200_000),
        exchange_rates: BTreeMap::from([("JPY".to_owned(), 9.1)]),
        ..TripSettings::default()
    };
    let replaced = parse_over(notes, money, "Existing", existing);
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
