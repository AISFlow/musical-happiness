//! The rollup itself: every expense into the sums of a trip, and the sums into the
//! summary and the transfers that settle it, at most one fewer than the people who owe
//! or are owed.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    TripCategoryTotal, TripCurrencyTotal, TripDayExpenseTotal, TripSettlementSummary,
    TripSettlementTransfer, TripTravelerBalance, convert_to_home_minor, is_traveler_active_on,
    split_equal_minor,
};
use crate::trip::{
    TripExpense, TripExpenseCategory, TripExpenseSplitMode, TripSettings, TripTraveler,
};

/// Computes the complete multi-currency expense rollup and minimal-transfer settlement plan.
///
/// An expense enters the balances only when its payer is a traveler of the trip and at
/// least one traveler shares it: then the payer is credited exactly what its sharers are
/// charged, so the travelers' nets always sum to zero. One without a payer, or whose
/// payer or every sharer has been deleted, is counted in `unassignedHomeMinor` and named in
/// `unassignedExpenseIds` instead. `all_active_on_date` on a day nobody is active is shared
/// by every traveler.
#[must_use]
pub fn compute_trip_settlement(
    settings: &TripSettings,
    travelers: &[TripTraveler],
    expenses: &[TripExpense],
) -> TripSettlementSummary {
    let mut ordered_travelers: Vec<&TripTraveler> = travelers.iter().collect();
    ordered_travelers.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.id.cmp(&b.id))
    });
    let rank: BTreeMap<&str, usize> = ordered_travelers
        .iter()
        .enumerate()
        .map(|(idx, t)| (t.id.as_str(), idx))
        .collect();
    let mut totals = Totals {
        paid: vec![0; ordered_travelers.len()],
        owed: vec![0; ordered_travelers.len()],
        ..Totals::default()
    };
    for expense in expenses {
        totals.add_expense(settings, expense, &ordered_travelers, &rank);
    }
    totals.into_summary(settings, &ordered_travelers)
}

/// The sums of [`compute_trip_settlement`], kept in `i128` so that no sum of a trip's
/// expenses leaves its range; each is clamped into `i64` once, at the end.
#[derive(Debug, Default)]
struct Totals {
    paid: Vec<i128>,
    owed: Vec<i128>,
    by_currency: BTreeMap<String, (i128, i128)>,
    by_category: BTreeMap<&'static str, (TripExpenseCategory, i128)>,
    by_day: BTreeMap<String, i128>,
    unmapped: BTreeSet<String>,
    total_home: i128,
    unassigned_home: i128,
    unassigned_ids: Vec<String>,
}

impl Totals {
    fn add_expense(
        &mut self,
        settings: &TripSettings,
        expense: &TripExpense,
        ordered_travelers: &[&TripTraveler],
        rank: &BTreeMap<&str, usize>,
    ) {
        let code = expense.currency.to_ascii_uppercase();
        let amount = i128::from(expense.amount_minor);
        let Some(home_minor) = convert_to_home_minor(
            expense.amount_minor,
            &code,
            &settings.home_currency,
            &settings.exchange_rates,
        ) else {
            self.unmapped.insert(code.clone());
            self.by_currency.entry(code).or_insert((0, 0)).0 += amount;
            return;
        };
        let home = i128::from(home_minor);
        self.total_home += home;
        let cur = self.by_currency.entry(code).or_insert((0, 0));
        cur.0 += amount;
        cur.1 += home;
        self.by_category
            .entry(expense.category.as_str())
            .or_insert((expense.category, 0))
            .1 += home;
        *self.by_day.entry(expense.expense_date.clone()).or_insert(0) += home;
        if home_minor == 0 {
            return;
        }
        let payer = expense
            .paid_by_traveler_id
            .as_deref()
            .and_then(|id| rank.get(id))
            .copied();
        let shares = expense_shares(expense, home_minor, ordered_travelers, rank);
        match payer {
            Some(payer) if !shares.is_empty() => {
                self.paid[payer] += home;
                for (idx, share) in shares {
                    self.owed[idx] += share;
                }
            }
            _ => {
                self.unassigned_home += home;
                self.unassigned_ids.push(expense.id.clone());
            }
        }
    }

    fn into_summary(
        self,
        settings: &TripSettings,
        ordered_travelers: &[&TripTraveler],
    ) -> TripSettlementSummary {
        let totals_by_day = build_day_totals(self.by_day, ordered_travelers);
        let nets: Vec<i128> = self
            .paid
            .iter()
            .zip(&self.owed)
            .map(|(paid, owed)| paid - owed)
            .collect();
        let traveler_balances =
            build_traveler_balances(ordered_travelers, &self.paid, &self.owed, &nets);
        let transfers = minimize_transfers(&traveler_balances, &nets);
        let total_home_minor = clamp_i64(self.total_home);
        TripSettlementSummary {
            home_currency: settings.home_currency.to_ascii_uppercase(),
            total_home_minor,
            budget_home_minor: settings.budget_home_minor,
            remaining_budget_home_minor: settings
                .budget_home_minor
                .map(|budget| budget.saturating_sub(total_home_minor)),
            totals_by_currency: self
                .by_currency
                .into_iter()
                .map(|(currency, (amount_minor, home_minor))| TripCurrencyTotal {
                    currency,
                    amount_minor: clamp_i64(amount_minor),
                    home_minor: clamp_i64(home_minor),
                })
                .collect(),
            totals_by_category: self
                .by_category
                .into_values()
                .map(|(category, home_minor)| TripCategoryTotal {
                    category,
                    home_minor: clamp_i64(home_minor),
                })
                .collect(),
            totals_by_day,
            traveler_balances,
            transfers,
            unmapped_currencies: self.unmapped.into_iter().collect(),
            unassigned_home_minor: clamp_i64(self.unassigned_home),
            unassigned_expense_ids: self.unassigned_ids,
        }
    }
}

/// `value` clamped into `i64`.
fn clamp_i64(value: i128) -> i64 {
    i64::try_from(value).unwrap_or(if value < 0 { i64::MIN } else { i64::MAX })
}

fn build_traveler_balances(
    ordered_travelers: &[&TripTraveler],
    paid: &[i128],
    owed: &[i128],
    nets: &[i128],
) -> Vec<TripTravelerBalance> {
    ordered_travelers
        .iter()
        .enumerate()
        .map(|(idx, t)| TripTravelerBalance {
            traveler_id: t.id.clone(),
            traveler_name: t.name.clone(),
            paid_home_minor: clamp_i64(paid[idx]),
            owed_home_minor: clamp_i64(owed[idx]),
            net_home_minor: clamp_i64(nets[idx]),
        })
        .collect()
}

fn build_day_totals(
    by_day: BTreeMap<String, i128>,
    ordered_travelers: &[&TripTraveler],
) -> Vec<TripDayExpenseTotal> {
    by_day
        .into_iter()
        .map(|(day_date, home_minor)| {
            let active_traveler_count = ordered_travelers
                .iter()
                .filter(|t| is_traveler_active_on(t, &day_date))
                .count();
            TripDayExpenseTotal {
                day_date,
                home_minor: clamp_i64(home_minor),
                active_traveler_count,
            }
        })
        .collect()
}

/// What each traveler is charged of `home_minor`, by rank: the shares sum to `home_minor`
/// exactly, or the list is empty when no traveler of the trip shares the expense.
fn expense_shares(
    expense: &TripExpense,
    home_minor: i64,
    ordered_travelers: &[&TripTraveler],
    rank: &BTreeMap<&str, usize>,
) -> Vec<(usize, i128)> {
    let equal = |participants: Vec<usize>| -> Vec<(usize, i128)> {
        let shares = split_equal_minor(home_minor, participants.len());
        participants
            .into_iter()
            .zip(shares.into_iter().map(i128::from))
            .collect()
    };
    match expense.split_mode {
        TripExpenseSplitMode::AllActiveOnDate => {
            let active: Vec<usize> = ordered_travelers
                .iter()
                .enumerate()
                .filter(|(_, t)| is_traveler_active_on(t, &expense.expense_date))
                .map(|(idx, _)| idx)
                .collect();
            if active.is_empty() {
                equal((0..ordered_travelers.len()).collect())
            } else {
                equal(active)
            }
        }
        TripExpenseSplitMode::EqualSelected => {
            let mut participants: Vec<usize> = expense
                .splits
                .iter()
                .filter_map(|s| rank.get(s.traveler_id.as_str()).copied())
                .collect();
            participants.sort_unstable();
            participants.dedup();
            equal(participants)
        }
        TripExpenseSplitMode::ExactAmounts => exact_shares(expense, home_minor, rank),
    }
}

/// Spreads `home_minor` over the exact shares of the travelers still in the trip, in
/// proportion to them, by the largest remainder (ties to the lower rank).
fn exact_shares(
    expense: &TripExpense,
    home_minor: i64,
    rank: &BTreeMap<&str, usize>,
) -> Vec<(usize, i128)> {
    let mut rows: Vec<(usize, i128)> = expense
        .splits
        .iter()
        .filter_map(|s| {
            Some((
                *rank.get(s.traveler_id.as_str())?,
                i128::from(s.share_minor.max(0)),
            ))
        })
        .collect();
    rows.sort_by_key(|&(idx, _)| idx);
    let total_src: i128 = rows.iter().map(|&(_, s)| s).sum();
    if total_src <= 0 {
        return Vec::new();
    }
    let home = i128::from(home_minor);
    let mut allocated = 0_i128;
    let mut shares: Vec<(usize, i128, i128)> = Vec::with_capacity(rows.len());
    for (idx, src_share) in rows {
        let num = home * src_share;
        let floor = num / total_src;
        allocated += floor;
        shares.push((idx, floor, num % total_src));
    }
    let mut leftover = home - allocated;
    shares.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    for entry in &mut shares {
        if leftover <= 0 {
            break;
        }
        entry.1 += 1;
        leftover -= 1;
    }
    shares
        .into_iter()
        .map(|(idx, share, _)| (idx, share))
        .collect()
}

/// The transfers that settle `nets` (by rank, as `balances`), largest debtor to largest
/// creditor first: at most one fewer than the people who owe or are owed, which is not
/// always the fewest there are. The nets are the unclamped `i128` ones and the amounts
/// are held as magnitudes (`u128`), so no input negates or overflows; an amount is
/// clamped into `i64` only where it is written out.
fn minimize_transfers(
    balances: &[TripTravelerBalance],
    nets: &[i128],
) -> Vec<TripSettlementTransfer> {
    let mut debtors: Vec<(usize, u128)> = nets
        .iter()
        .enumerate()
        .filter(|(_, net)| **net < 0)
        .map(|(idx, net)| (idx, net.unsigned_abs()))
        .collect();
    let mut creditors: Vec<(usize, u128)> = nets
        .iter()
        .enumerate()
        .filter(|(_, net)| **net > 0)
        .map(|(idx, net)| (idx, net.unsigned_abs()))
        .collect();

    let mut transfers = Vec::new();
    while !debtors.is_empty() && !creditors.is_empty() {
        debtors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        creditors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let (d_idx, d_amt) = debtors[0];
        let (c_idx, c_amt) = creditors[0];
        let pay = d_amt.min(c_amt);
        if pay == 0 {
            break;
        }
        transfers.push(TripSettlementTransfer {
            from_traveler_id: balances[d_idx].traveler_id.clone(),
            from_traveler_name: balances[d_idx].traveler_name.clone(),
            to_traveler_id: balances[c_idx].traveler_id.clone(),
            to_traveler_name: balances[c_idx].traveler_name.clone(),
            amount_home_minor: i64::try_from(pay).unwrap_or(i64::MAX),
        });
        if d_amt == pay {
            debtors.remove(0);
        } else {
            debtors[0].1 = d_amt - pay;
        }
        if c_amt == pay {
            creditors.remove(0);
        } else {
            creditors[0].1 = c_amt - pay;
        }
    }
    transfers
}
