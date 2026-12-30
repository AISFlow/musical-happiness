//! Integer minor-unit multi-currency expense rollup and minimal-transfer settlement engine.
//!
//! All monetary amounts are kept in integer minor units (e.g., won for KRW/JPY, cents for
//! USD/EUR). Remainder minor units during equal splits are distributed deterministically
//! (`+1` to the earliest travelers by `(sortOrder, id)`) so every split sums strictly to
//! the converted expense total with zero rounding drift.

mod currency;
mod rollup;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use self::currency::currency_minor_exponent;
pub use self::rollup::compute_trip_settlement;
use crate::trip::{TRIP_MAX_AMOUNT_MINOR, TripExpenseCategory, TripTraveler};

/// Spending totals for one original currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripCurrencyTotal {
    /// ISO 4217 currency code.
    pub currency: String,
    /// Total spent in this currency's minor units.
    pub amount_minor: i64,
    /// Converted total in the trip's `homeCurrency` minor units.
    pub home_minor: i64,
}

/// Spending total for one expense category in home currency minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripCategoryTotal {
    /// Expense category.
    pub category: TripExpenseCategory,
    /// Total spent in `homeCurrency` minor units.
    pub home_minor: i64,
}

/// Spending total for one calendar day with its active headcount.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripDayExpenseTotal {
    /// Calendar date (`YYYY-MM-DD`).
    pub day_date: String,
    /// Total spent on this date in `homeCurrency` minor units.
    pub home_minor: i64,
    /// Number of travelers active on `dayDate`.
    pub active_traveler_count: usize,
}

/// One traveler's paid, owed, and net balance in `homeCurrency` minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripTravelerBalance {
    /// Traveler identifier.
    pub traveler_id: String,
    /// Traveler display name.
    pub traveler_name: String,
    /// Total paid by this traveler (home minor units).
    pub paid_home_minor: i64,
    /// Total owed by this traveler (home minor units).
    pub owed_home_minor: i64,
    /// `paidHomeMinor - owedHomeMinor` (`> 0` receives money, `< 0` owes money).
    pub net_home_minor: i64,
}

/// One transfer, from a debtor to a creditor, of those that settle the balances.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripSettlementTransfer {
    /// Debtor traveler identifier.
    pub from_traveler_id: String,
    /// Debtor traveler display name.
    pub from_traveler_name: String,
    /// Creditor traveler identifier.
    pub to_traveler_id: String,
    /// Creditor traveler display name.
    pub to_traveler_name: String,
    /// Transfer amount in `homeCurrency` minor units (`> 0`).
    pub amount_home_minor: i64,
}

/// A trip's expenses summed in every currency, by category and by day, against its
/// budget, with each traveler's balance and the transfers that settle them, made by the
/// largest debtor paying the largest creditor first.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripSettlementSummary {
    /// Trip settlement / home currency code (e.g. `"KRW"`).
    pub home_currency: String,
    /// Grand total across all convertible expenses in `homeCurrency` minor units.
    pub total_home_minor: i64,
    /// The trip's budget in `homeCurrency` minor units, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_home_minor: Option<i64>,
    /// What is left of the budget after `totalHomeMinor`: below zero once it is spent
    /// past; left out without a budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_budget_home_minor: Option<i64>,
    /// Totals grouped by original currency code.
    pub totals_by_currency: Vec<TripCurrencyTotal>,
    /// Totals grouped by expense category.
    pub totals_by_category: Vec<TripCategoryTotal>,
    /// Totals grouped by date with active headcount per date.
    pub totals_by_day: Vec<TripDayExpenseTotal>,
    /// Per-traveler paid, owed, and net balances ordered by `(sortOrder, id)`.
    pub traveler_balances: Vec<TripTravelerBalance>,
    /// The transfers that settle the balances (`<= travelers.len() - 1`), the largest debtor
    /// paying the largest creditor first.
    pub transfers: Vec<TripSettlementTransfer>,
    /// Distinct currency codes of the expenses left out of every home-currency total: no
    /// usable exchange rate, or an amount that converts to more than 10^15 minor units.
    pub unmapped_currencies: Vec<String>,
    /// Total of the expenses no traveler balance carries (`homeCurrency` minor units): no
    /// payer, or the payer or every sharer has been deleted from the trip.
    pub unassigned_home_minor: i64,
    /// Identifiers of the expenses counted in `unassignedHomeMinor`, in expense order.
    pub unassigned_expense_ids: Vec<String>,
}

/// Converts `amount_minor` in `currency` to integer minor units of `home_currency`
/// using `exchange_rates` (`1 major unit of currency = rate major units of home_currency`).
///
/// `None` when the currency has no usable rate, or when the converted amount is above
/// [`TRIP_MAX_AMOUNT_MINOR`]: the settlement then reports the expense's currency as
/// unmapped, so a trip's sums stay inside `i64` whatever its rates.
#[must_use]
pub fn convert_to_home_minor(
    amount_minor: i64,
    currency: &str,
    home_currency: &str,
    exchange_rates: &BTreeMap<String, f64>,
) -> Option<i64> {
    let src = currency.to_ascii_uppercase();
    let home = home_currency.to_ascii_uppercase();
    if src == home {
        return Some(amount_minor);
    }
    let rate = exchange_rates
        .get(&src)
        .or_else(|| exchange_rates.get(currency))
        .copied()?;
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let src_scale = 10_f64.powi(i32::try_from(currency_minor_exponent(&src)).unwrap_or(2));
    let home_scale = 10_f64.powi(i32::try_from(currency_minor_exponent(&home)).unwrap_or(2));
    let home_minor = (i64_to_f64(amount_minor) / src_scale) * rate * home_scale;
    f64_to_rounded_i64(home_minor)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "expense minor units fit cleanly in f64 during FX conversion"
)]
fn i64_to_f64(value: i64) -> f64 {
    value as f64
}

/// `value` rounded to an amount in minor units, or `None` when it is not finite or its
/// magnitude is above [`TRIP_MAX_AMOUNT_MINOR`], the most an expense may hold.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "result is finite and within TRIP_MAX_AMOUNT_MINOR, far inside i64, before rounding"
)]
fn f64_to_rounded_i64(value: f64) -> Option<i64> {
    if !value.is_finite() || value.abs() > i64_to_f64(TRIP_MAX_AMOUNT_MINOR) {
        return None;
    }
    Some(value.round() as i64)
}

/// Returns whether `traveler` is active on `day_date` (`YYYY-MM-DD`).
#[must_use]
pub fn is_traveler_active_on(traveler: &TripTraveler, day_date: &str) -> bool {
    let after_start = traveler
        .active_from
        .as_deref()
        .is_none_or(|from| day_date >= from);
    let before_end = traveler
        .active_until
        .as_deref()
        .is_none_or(|until| day_date <= until);
    after_start && before_end
}

/// Splits `total_minor` evenly across `count` shares with deterministic remainder distribution.
#[must_use]
pub fn split_equal_minor(total_minor: i64, count: usize) -> Vec<i64> {
    let Ok(n) = i64::try_from(count) else {
        return Vec::new();
    };
    if n <= 0 {
        return Vec::new();
    }
    let base = total_minor / n;
    let rem = total_minor % n;
    let step = if rem >= 0 { 1 } else { -1 };
    let rem_abs = usize::try_from(rem.abs()).unwrap_or(0);
    (0..count)
        .map(|i| if i < rem_abs { base + step } else { base })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trip::{TripExpense, TripExpenseSplitMode, TripSettings};

    fn traveler(id: &str, order: i32, from: Option<&str>, until: Option<&str>) -> TripTraveler {
        TripTraveler {
            id: id.to_owned(),
            sort_order: order,
            name: id.to_owned(),
            active_from: from.map(str::to_owned),
            active_until: until.map(str::to_owned),
            ..TripTraveler::default()
        }
    }

    #[test]
    fn multi_currency_headcount_changes_4_to_3_to_2_settle_exactly() {
        let mut rates = BTreeMap::new();
        rates.insert("USD".to_owned(), 1380.0);
        let settings = TripSettings {
            home_currency: "KRW".to_owned(),
            default_trip_currency: "USD".to_owned(),
            exchange_rates: rates,
            ..TripSettings::default()
        };
        // 4 travelers on Day 1, 3 on Day 2 (D leaves after Day 1), 2 on Day 3 (C leaves after Day 2).
        let travelers = vec![
            traveler("A", 0, Some("2026-07-01"), Some("2026-07-03")),
            traveler("B", 1, Some("2026-07-01"), Some("2026-07-03")),
            traveler("C", 2, Some("2026-07-01"), Some("2026-07-02")),
            traveler("D", 3, Some("2026-07-01"), Some("2026-07-01")),
        ];
        let expenses = vec![
            // Day 1 (4 active): $100.00 = 138,000 KRW paid by A -> 34,500 each
            TripExpense {
                id: "e1".to_owned(),
                expense_date: "2026-07-01".to_owned(),
                category: TripExpenseCategory::Food,
                title: "Day 1 Dinner".to_owned(),
                paid_by_traveler_id: Some("A".to_owned()),
                amount_minor: 10_000,
                currency: "USD".to_owned(),
                split_mode: TripExpenseSplitMode::AllActiveOnDate,
                ..TripExpense::default()
            },
            // Day 2 (3 active: A, B, C): 100,000 KRW paid by B -> 33,334 + 33,333 + 33,333
            TripExpense {
                id: "e2".to_owned(),
                expense_date: "2026-07-02".to_owned(),
                category: TripExpenseCategory::Lodging,
                title: "Day 2 Motel".to_owned(),
                paid_by_traveler_id: Some("B".to_owned()),
                amount_minor: 100_000,
                currency: "KRW".to_owned(),
                split_mode: TripExpenseSplitMode::AllActiveOnDate,
                ..TripExpense::default()
            },
            // Day 3 (2 active: A, B): $50.00 = 69,000 KRW paid by A -> 34,500 each
            TripExpense {
                id: "e3".to_owned(),
                expense_date: "2026-07-03".to_owned(),
                category: TripExpenseCategory::Transport,
                title: "Day 3 Fuel".to_owned(),
                paid_by_traveler_id: Some("A".to_owned()),
                amount_minor: 5_000,
                currency: "USD".to_owned(),
                split_mode: TripExpenseSplitMode::AllActiveOnDate,
                ..TripExpense::default()
            },
        ];

        let summary = compute_trip_settlement(&settings, &travelers, &expenses);
        assert_eq!(summary.total_home_minor, 307_000, "grand total KRW");
        assert_eq!(summary.totals_by_day.len(), 3, "three days");
        assert_eq!(
            summary.totals_by_day[0].active_traveler_count, 4,
            "day 1: 4"
        );
        assert_eq!(
            summary.totals_by_day[1].active_traveler_count, 3,
            "day 2: 3"
        );
        assert_eq!(
            summary.totals_by_day[2].active_traveler_count, 2,
            "day 3: 2"
        );

        let sum_net: i64 = summary
            .traveler_balances
            .iter()
            .map(|b| b.net_home_minor)
            .sum();
        assert_eq!(sum_net, 0, "net balances sum strictly to zero");
        let sum_owed: i64 = summary
            .traveler_balances
            .iter()
            .map(|b| b.owed_home_minor)
            .sum();
        assert_eq!(sum_owed, 307_000, "zero rounding drift");

        // A owed: 34500 + 33334 + 34500 = 102334; paid 207000 -> net +104666
        // B owed: 34500 + 33333 + 34500 = 102333; paid 100000 -> net -2333
        // C owed: 34500 + 33333 = 67833; paid 0 -> net -67833
        // D owed: 34500; paid 0 -> net -34500
        assert_eq!(
            summary.traveler_balances[0].net_home_minor, 104_666,
            "A net"
        );
        assert_eq!(summary.traveler_balances[1].net_home_minor, -2_333, "B net");
        assert_eq!(
            summary.traveler_balances[2].net_home_minor, -67_833,
            "C net"
        );
        assert_eq!(
            summary.traveler_balances[3].net_home_minor, -34_500,
            "D net"
        );

        assert!(
            summary.transfers.len() < travelers.len(),
            "minimal transfers <= N-1"
        );
        let transfer_sum: i64 = summary.transfers.iter().map(|t| t.amount_home_minor).sum();
        assert_eq!(transfer_sum, 104_666, "transfers settle A exactly");
    }
}

#[cfg(test)]
mod conservation;
