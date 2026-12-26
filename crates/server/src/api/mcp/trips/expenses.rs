//! The expenses of a trip as an agent reads and writes them: an amount in the units
//! people write (`12.34`) or in minor units, split among everyone there that day, among
//! some alike, or in exact shares.

use fvoci_model::{
    ApiTokenScope, NewTripExpense, TripExpense, TripExpenseCategory, TripExpensePatch,
    TripExpenseSplitInput, TripExpenseSplitMode, currency_minor_exponent,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{Settlement, index, page_start};
use crate::api::mcp::done::Done;
use crate::api::mcp::reads::to_json;
use crate::api::mcp::tools::{McpPayload, ToolError, enter_trips};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// How many expenses a page of `get_trip` holds.
const EXPENSES_GIVEN: u32 = 200;

/// Arguments for `save_trip_expense`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct SaveTripExpenseArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The trip (`list_trips`).
    trip_id: String,
    /// The expense to change (`get_trip`); a new one if left out.
    #[serde(default)]
    expense_id: Option<String>,
    /// What it was for. Needed for a new one.
    #[serde(default)]
    title: Option<String>,
    /// The day it was paid (`YYYY-MM-DD`). Needed for a new one.
    #[serde(default)]
    date: Option<String>,
    /// What kind of cost it is; `other` for a new one that says none.
    #[serde(default)]
    #[schema(inline)]
    category: Option<TripExpenseCategory>,
    /// The amount as people write it (`12.34` USD, `12000` KRW). This or `amountMinor`
    /// for a new one.
    #[serde(default)]
    #[schema(minimum = 0.0)]
    amount: Option<f64>,
    /// The amount in the currency's minor units (`1234` for 12.34 USD).
    #[serde(default)]
    #[schema(minimum = 0)]
    amount_minor: Option<i64>,
    /// Its ISO 4217 currency; the trip's own (`defaultTripCurrency`) for a new one that
    /// says none. A change of it is sent with the amount.
    #[serde(default)]
    currency: Option<String>,
    /// The traveler who paid (`get_trip`); empty for nobody.
    #[serde(default)]
    paid_by_traveler_id: Option<String>,
    /// Who it is split among: everyone on the trip that day (`all_active_on_date`, also
    /// for a new one that says none), the `participants` alike (`equal_selected`), or
    /// each `participants` share (`exact_amounts`).
    #[serde(default)]
    #[schema(inline)]
    split_mode: Option<TripExpenseSplitMode>,
    /// Who shares it, all of them, sent with `splitMode`.
    #[serde(default)]
    #[schema(inline)]
    participants: Option<Vec<ParticipantArgument>>,
    /// A note of it.
    #[serde(default)]
    notes: Option<String>,
}

/// A traveler who shares an expense.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ParticipantArgument {
    /// The traveler (`get_trip`).
    traveler_id: String,
    /// Their share as people write it, for `exact_amounts`.
    #[serde(default)]
    #[schema(minimum = 0.0)]
    share: Option<f64>,
    /// Their share in minor units, for `exact_amounts`.
    #[serde(default)]
    #[schema(minimum = 0)]
    share_minor: Option<i64>,
    /// How many shares they take, for `equal_selected`; 1 if left out.
    #[serde(default)]
    #[schema(minimum = 1)]
    weight: Option<i32>,
}

/// An expense as `get_trip` and `save_trip_expense` answer with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReadExpense {
    id: String,
    date: String,
    category: TripExpenseCategory,
    title: String,
    paid_by_traveler_id: Option<String>,
    amount: String,
    amount_minor: i64,
    currency: String,
    split_mode: TripExpenseSplitMode,
    participants: Vec<ReadParticipant>,
    notes: String,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadParticipant {
    traveler_id: String,
    share_minor: i64,
    weight: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SavedExpense {
    expense: ReadExpense,
    settlement: Settlement,
}

impl From<TripExpense> for ReadExpense {
    fn from(expense: TripExpense) -> Self {
        Self {
            id: expense.id,
            date: expense.expense_date,
            category: expense.category,
            title: expense.title,
            paid_by_traveler_id: expense.paid_by_traveler_id,
            amount: major_of(expense.amount_minor, &expense.currency),
            amount_minor: expense.amount_minor,
            currency: expense.currency,
            split_mode: expense.split_mode,
            participants: expense
                .splits
                .into_iter()
                .map(|split| ReadParticipant {
                    traveler_id: split.traveler_id,
                    share_minor: split.share_minor,
                    weight: split.weight,
                })
                .collect(),
            notes: expense.notes,
            updated_at: expense.updated_at,
        }
    }
}

/// The page `page`, from 0, of `expenses`, which are in the order of their days: the
/// latest day first.
pub(super) fn expenses_page(expenses: Vec<TripExpense>, page: u32) -> Vec<ReadExpense> {
    expenses
        .into_iter()
        .rev()
        .skip(page_start(page, EXPENSES_GIVEN))
        .take(index(EXPENSES_GIVEN))
        .map(ReadExpense::from)
        .collect()
}

/// How many digits of an amount in minor units of `currency` are its decimals.
fn decimals(currency: &str) -> usize {
    index(currency_minor_exponent(currency.trim()))
}

/// `minor` units of `currency` as people write them (`12.34`).
fn major_of(minor: i64, currency: &str) -> String {
    let decimals = decimals(currency);
    if decimals == 0 {
        return minor.to_string();
    }
    let sign = if minor < 0 { "-" } else { "" };
    let digits = format!("{:0>width$}", minor.unsigned_abs(), width = decimals + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    format!("{sign}{whole}.{fraction}")
}

/// `amount` of `currency` in its minor units, read from its decimal digits so that no
/// rounding comes in; `None` for one with more decimals than the currency has, or out
/// of any range.
fn minor_of(amount: f64, currency: &str) -> Option<i64> {
    let decimals = decimals(currency);
    let text = amount.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if fraction.len() > decimals {
        return None;
    }
    format!("{whole}{fraction:0<decimals$}").parse().ok()
}

/// The amount an argument gives in minor units: `minor` as it is, or `major` read in
/// `currency`; refused at `member` where the currency has no such amount.
fn amount_of(
    (major, minor): (Option<f64>, Option<i64>),
    currency: &str,
    member: &str,
) -> Result<Option<i64>, ToolError> {
    match (major, minor) {
        (Some(_), Some(_)) => Err(ToolError::arguments(
            "an amount is sent as people write it or in minor units, not both",
        )),
        (None, minor) => Ok(minor),
        (Some(major), None) => match minor_of(major, currency) {
            Some(minor) => Ok(Some(minor)),
            None => Err(AppError::bad_request(format_args!(
                "{major} is no amount of {currency}, which has {} decimals",
                decimals(currency)
            ))
            .with_field(member)
            .into()),
        },
    }
}

/// The shares `participants` ask for in `mode`, in `currency`.
fn splits_of(
    participants: Vec<ParticipantArgument>,
    mode: Option<TripExpenseSplitMode>,
    currency: &str,
) -> Result<Vec<TripExpenseSplitInput>, ToolError> {
    let exact = match mode {
        Some(TripExpenseSplitMode::ExactAmounts) => true,
        Some(TripExpenseSplitMode::EqualSelected) => false,
        Some(TripExpenseSplitMode::AllActiveOnDate) | None => {
            return Err(ToolError::arguments(
                "participants are sent with splitMode equal_selected or exact_amounts",
            ));
        }
    };
    let mut splits = Vec::with_capacity(participants.len());
    for participant in participants {
        let given = (participant.share, participant.share_minor);
        let share = amount_of(given, currency, "participants")?;
        if share.is_some() != exact {
            return Err(ToolError::arguments(
                "each participant has a share or shareMinor for exact_amounts, and none \
                 for equal_selected",
            ));
        }
        splits.push(TripExpenseSplitInput {
            traveler_id: participant.traveler_id,
            share_minor: share.unwrap_or(0),
            weight: participant.weight.unwrap_or(1),
        });
    }
    Ok(splits)
}

/// `error` of an expense, at the arguments that go by another name.
fn at_arguments(error: AppError) -> AppError {
    error
        .moved("/expenseDate", "/date")
        .moved("/splits", "/participants")
}

/// Makes an expense of a trip, or changes one, and answers with who owes whom after it.
pub(in crate::api::mcp) async fn save_trip_expense(
    app: &App,
    caller: &Caller,
    arguments: SaveTripExpenseArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter_trips(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let trip_id = arguments.trip_id.clone();
    let (expense, done) = match arguments.expense_id.clone() {
        None => {
            let expense = new_expense(&ws, arguments).await?;
            let done = Done::made(&expense.id);
            (expense, done)
        }
        Some(expense_id) => {
            let expense = changed_expense(&ws, &expense_id, arguments).await?;
            let mut done = Done::changing(&expense.id);
            done.wrote();
            (expense, done)
        }
    };
    let settlement = ws
        .app
        .trip_settlement_now(&trip_id, &ws.caller.user_id)
        .await
        .map_err(|error| done.told(error))?;
    done.finish(to_json(&SavedExpense {
        expense: expense.into(),
        settlement: settlement.into(),
    }))
}

async fn new_expense(
    ws: &InWorkspace,
    arguments: SaveTripExpenseArguments,
) -> Result<TripExpense, ToolError> {
    let (Some(title), Some(date)) = (arguments.title, arguments.date) else {
        return Err(ToolError::arguments("a new expense has a title and a date"));
    };
    let (trip_id, user_id) = (&arguments.trip_id, &ws.caller.user_id);
    let currency = if let Some(currency) = arguments.currency {
        currency
    } else {
        let (settings, _) = ws.app.trip_expenses_for_editor(trip_id, user_id).await?;
        settings.default_trip_currency
    };
    let given = (arguments.amount, arguments.amount_minor);
    let Some(amount_minor) = amount_of(given, &currency, "amount")? else {
        return Err(ToolError::arguments(
            "a new expense has an amount or an amountMinor",
        ));
    };
    let splits = arguments
        .participants
        .map(|participants| splits_of(participants, arguments.split_mode, &currency))
        .transpose()?;
    let new = NewTripExpense {
        expense_date: date,
        category: arguments.category.unwrap_or_default(),
        title,
        paid_by_traveler_id: arguments.paid_by_traveler_id.filter(|id| !id.is_empty()),
        amount_minor,
        currency,
        split_mode: arguments.split_mode.unwrap_or_default(),
        splits: splits.unwrap_or_default(),
        notes: arguments.notes.unwrap_or_default(),
        file_ids: Vec::new(),
    };
    Ok(ws
        .app
        .create_trip_expense(trip_id, user_id, &new)
        .await
        .map_err(at_arguments)?)
}

async fn changed_expense(
    ws: &InWorkspace,
    expense_id: &str,
    arguments: SaveTripExpenseArguments,
) -> Result<TripExpense, ToolError> {
    let (trip_id, user_id) = (&arguments.trip_id, &ws.caller.user_id);
    let given = (arguments.amount, arguments.amount_minor);
    if arguments.currency.is_some() && given == (None, None) {
        return Err(ToolError::arguments(
            "a change of currency is sent with the amount in it",
        ));
    }
    let currency = if let Some(currency) = &arguments.currency {
        currency.clone()
    } else {
        let (_, expenses) = ws.app.trip_expenses_for_editor(trip_id, user_id).await?;
        expenses
            .into_iter()
            .find(|expense| expense.id == expense_id)
            .ok_or_else(|| AppError::not_found("expense"))?
            .currency
    };
    let splits = arguments
        .participants
        .map(|participants| splits_of(participants, arguments.split_mode, &currency))
        .transpose()?;
    let patch = TripExpensePatch {
        expense_date: arguments.date,
        category: arguments.category,
        title: arguments.title,
        paid_by_traveler_id: arguments
            .paid_by_traveler_id
            .map(|id| (!id.is_empty()).then_some(id)),
        amount_minor: amount_of(given, &currency, "amount")?,
        // An amount people write is of the currency it was read in, whatever another
        // editor makes it meanwhile.
        currency: arguments
            .currency
            .or_else(|| given.0.is_some().then_some(currency)),
        split_mode: arguments.split_mode,
        splits,
        notes: arguments.notes,
        file_ids: None,
    };
    if patch == TripExpensePatch::default() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    Ok(ws
        .app
        .patch_trip_expense(trip_id, expense_id, user_id, &patch)
        .await
        .map_err(at_arguments)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amount_is_read_and_written_with_the_decimals_of_its_currency() {
        for (amount, currency, minor, text) in [
            (12.34, "USD", 1234, "12.34"),
            (12.5, "usd", 1250, "12.50"),
            (0.07, "EUR", 7, "0.07"),
            (0.0, "USD", 0, "0.00"),
            (12_000.0, "KRW", 12_000, "12000"),
            (1.234, "KWD", 1234, "1.234"),
            (1_234_567_890.12, "USD", 123_456_789_012, "1234567890.12"),
        ] {
            assert_eq!(
                minor_of(amount, currency),
                Some(minor),
                "{amount} {currency}"
            );
            assert_eq!(major_of(minor, currency), text, "{minor} {currency}");
        }
        for (amount, currency) in [
            (12.345, "USD"),
            (0.5, "KRW"),
            (1e300, "USD"),
            (f64::NAN, "USD"),
        ] {
            assert_eq!(minor_of(amount, currency), None, "{amount} {currency}");
        }
        assert_eq!(major_of(-5, "USD"), "-0.05");
    }
}
