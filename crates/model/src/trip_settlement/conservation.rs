//! Randomized checks that a settlement conserves money: the travelers' nets sum to zero,
//! the transfers settle every net, and every converted expense is either in the balances
//! or in `unassignedHomeMinor`.

use std::collections::BTreeMap;

use super::compute_trip_settlement;
use crate::trip::{
    TripExpense, TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode, TripSettings,
    TripTraveler,
};

/// A small xorshift generator: the cases are the same on every run, with no dependency.
#[derive(Debug)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u64) -> usize {
        usize::try_from(self.next() % bound).unwrap_or(0)
    }

    fn amount(&mut self) -> i64 {
        // Mostly everyday amounts, sometimes the largest one the API accepts.
        if self.below(10) == 0 {
            crate::trip::TRIP_MAX_AMOUNT_MINOR
        } else {
            i64::try_from(self.next() % 10_000_000).unwrap_or(0)
        }
    }
}

const DAYS: [&str; 5] = [
    "2026-07-01",
    "2026-07-02",
    "2026-07-03",
    "2026-07-04",
    "2026-07-05",
];

fn travelers(rng: &mut Rng) -> Vec<TripTraveler> {
    (0..rng.below(6))
        .map(|i| {
            let from = rng.below(4);
            let until = from + rng.below(3);
            TripTraveler {
                id: format!("t{i}"),
                name: format!("T{i}"),
                sort_order: i32::try_from(rng.below(3)).unwrap_or(0),
                active_from: (rng.below(2) == 0).then(|| DAYS[from].to_owned()),
                active_until: (rng.below(2) == 0).then(|| DAYS[until.min(4)].to_owned()),
                ..TripTraveler::default()
            }
        })
        .collect()
}

/// A traveler id of the trip, or of one deleted from it (`gone`).
fn someone(rng: &mut Rng) -> String {
    if rng.below(5) == 0 {
        "gone".to_owned()
    } else {
        format!("t{}", rng.below(6))
    }
}

fn expense(rng: &mut Rng, index: usize) -> TripExpense {
    let split_mode = match rng.below(3) {
        0 => TripExpenseSplitMode::AllActiveOnDate,
        1 => TripExpenseSplitMode::EqualSelected,
        _ => TripExpenseSplitMode::ExactAmounts,
    };
    let splits = (0..rng.below(5))
        .map(|_| TripExpenseSplit {
            traveler_id: someone(rng),
            share_minor: rng.amount(),
            weight: 1,
        })
        .collect();
    TripExpense {
        id: format!("e{index}"),
        expense_date: DAYS[rng.below(5)].to_owned(),
        category: TripExpenseCategory::Other,
        title: "x".to_owned(),
        paid_by_traveler_id: (rng.below(6) != 0).then(|| someone(rng)),
        amount_minor: rng.amount(),
        currency: ["KRW", "USD", "EUR", "XXX"][rng.below(4)].to_owned(),
        split_mode,
        splits,
        ..TripExpense::default()
    }
}

#[test]
fn every_random_trip_settles_to_zero_and_accounts_for_every_expense() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut rates = BTreeMap::new();
    rates.insert("USD".to_owned(), 1380.5);
    rates.insert("EUR".to_owned(), 1500.25);
    let settings = TripSettings {
        home_currency: "KRW".to_owned(),
        exchange_rates: rates,
        ..TripSettings::default()
    };
    for case in 0..500 {
        let travelers = travelers(&mut rng);
        let expenses: Vec<TripExpense> = (0..rng.below(40)).map(|i| expense(&mut rng, i)).collect();
        let summary = compute_trip_settlement(&settings, &travelers, &expenses);

        let nets: Vec<i128> = summary
            .traveler_balances
            .iter()
            .map(|b| i128::from(b.net_home_minor))
            .collect();
        assert_eq!(
            nets.iter().sum::<i128>(),
            0,
            "case {case}: nets sum to zero"
        );

        let mut settled = nets;
        for transfer in &summary.transfers {
            let from = summary
                .traveler_balances
                .iter()
                .position(|b| b.traveler_id == transfer.from_traveler_id)
                .expect("a debtor of the trip");
            let to = summary
                .traveler_balances
                .iter()
                .position(|b| b.traveler_id == transfer.to_traveler_id)
                .expect("a creditor of the trip");
            settled[from] += i128::from(transfer.amount_home_minor);
            settled[to] -= i128::from(transfer.amount_home_minor);
        }
        assert!(
            settled.iter().all(|&n| n == 0),
            "case {case}: transfers settle every net"
        );

        let paid: i128 = summary
            .traveler_balances
            .iter()
            .map(|b| i128::from(b.paid_home_minor))
            .sum();
        assert_eq!(
            paid + i128::from(summary.unassigned_home_minor),
            i128::from(summary.total_home_minor),
            "case {case}: every converted expense is paid by someone or unassigned"
        );
        if travelers.is_empty() {
            assert_eq!(paid, 0, "case {case}: nobody to pay");
        }
    }
}

#[test]
fn an_expense_on_a_day_nobody_is_active_is_shared_by_every_traveler() {
    let travelers = vec![
        TripTraveler {
            id: "a".to_owned(),
            active_from: Some("2026-07-02".to_owned()),
            ..TripTraveler::default()
        },
        TripTraveler {
            id: "b".to_owned(),
            sort_order: 1,
            active_from: Some("2026-07-02".to_owned()),
            ..TripTraveler::default()
        },
    ];
    let deposit = TripExpense {
        id: "deposit".to_owned(),
        expense_date: "2026-06-01".to_owned(),
        paid_by_traveler_id: Some("a".to_owned()),
        amount_minor: 100_000,
        currency: "KRW".to_owned(),
        split_mode: TripExpenseSplitMode::AllActiveOnDate,
        ..TripExpense::default()
    };
    let summary = compute_trip_settlement(&TripSettings::default(), &travelers, &[deposit]);
    assert_eq!(
        summary.traveler_balances[0].net_home_minor, 50_000,
        "a is owed half"
    );
    assert_eq!(
        summary.traveler_balances[1].net_home_minor, -50_000,
        "b owes half"
    );
    assert_eq!(summary.unassigned_home_minor, 0, "nothing unassigned");
}

#[test]
fn an_expense_of_a_deleted_payer_or_sharers_is_unassigned_not_lost() {
    let travelers = vec![TripTraveler {
        id: "a".to_owned(),
        ..TripTraveler::default()
    }];
    let gone_payer = TripExpense {
        id: "gone-payer".to_owned(),
        expense_date: "2026-07-01".to_owned(),
        paid_by_traveler_id: Some("gone".to_owned()),
        amount_minor: 700,
        currency: "KRW".to_owned(),
        ..TripExpense::default()
    };
    let gone_sharers = TripExpense {
        id: "gone-sharers".to_owned(),
        paid_by_traveler_id: Some("a".to_owned()),
        split_mode: TripExpenseSplitMode::ExactAmounts,
        splits: vec![TripExpenseSplit {
            traveler_id: "gone".to_owned(),
            share_minor: 300,
            weight: 1,
        }],
        amount_minor: 300,
        ..gone_payer.clone()
    };
    let summary = compute_trip_settlement(
        &TripSettings::default(),
        &travelers,
        &[gone_payer, gone_sharers],
    );
    assert_eq!(summary.traveler_balances[0].net_home_minor, 0, "a is even");
    assert_eq!(summary.unassigned_home_minor, 1_000, "both are unassigned");
    assert_eq!(
        summary.unassigned_expense_ids,
        ["gone-payer", "gone-sharers"],
        "named in order"
    );
}
