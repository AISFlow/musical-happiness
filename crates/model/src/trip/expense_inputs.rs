//! Request bodies for a trip's expenses and how each is split.

use serde::{Deserialize, Serialize};

use super::records::{TripExpenseCategory, TripExpenseSplitMode};
use super::validation::{
    TRIP_MAX_AMOUNT_MINOR, TRIP_MAX_NOTE_CHARS, TRIP_MAX_SPLITS_PER_EXPENSE, TRIP_MAX_TITLE_CHARS,
    check_amount, check_currency, check_file_ids, check_opt_date, check_required_text, check_text,
    default_weight,
};
use crate::date_value::is_calendar_date;
use crate::refusal::{RefusalReason, Refusals};

/// Split input entry supplied on expense creation or patch.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TripExpenseSplitInput {
    /// Traveler identifier.
    pub traveler_id: String,
    /// Share in minor units (used for `exact_amounts`; ignored or `0` for `equal_selected`).
    #[serde(default)]
    #[schema(minimum = 0, maximum = 1_000_000_000_000_000_i64)]
    pub share_minor: i64,
    /// Optional positive weight (defaults to 1).
    #[serde(default = "default_weight")]
    #[schema(minimum = 1)]
    pub weight: i32,
}

/// Body for `POST .../expenses`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTripExpense {
    /// Calendar date of the expense (`YYYY-MM-DD`).
    pub expense_date: String,
    /// Spending category.
    #[serde(default)]
    pub category: TripExpenseCategory,
    /// Expense title.
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    /// Optional traveler who paid.
    #[serde(default)]
    pub paid_by_traveler_id: Option<String>,
    /// Amount in minor currency units (`>= 0`).
    #[schema(minimum = 0, maximum = 1_000_000_000_000_000_i64)]
    pub amount_minor: i64,
    /// Currency code (e.g. `"USD"`, `"KRW"`).
    #[schema(min_length = 1, max_length = 8, pattern = "^[A-Za-z]{1,8}$")]
    pub currency: String,
    /// Split mode.
    #[serde(default)]
    pub split_mode: TripExpenseSplitMode,
    /// Explicit split participants for `equal_selected` / `exact_amounts`.
    #[serde(default)]
    #[schema(max_items = 100)]
    pub splits: Vec<TripExpenseSplitInput>,
    /// Optional notes.
    #[serde(default)]
    #[schema(max_length = 4000)]
    pub notes: String,
    /// Attached receipt file IDs.
    #[serde(default)]
    #[schema(max_items = 20)]
    pub file_ids: Vec<String>,
}

impl NewTripExpense {
    /// Validates an expense and its split configuration.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when date, amount, currency, or split totals are invalid.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !is_calendar_date(&self.expense_date) {
            refused.refuse(
                "expenseDate",
                RefusalReason::InvalidFormat,
                "expenseDate must be YYYY-MM-DD",
            );
        }
        check_required_text(&mut refused, "title", &self.title, TRIP_MAX_TITLE_CHARS);
        check_amount(&mut refused, "amountMinor", self.amount_minor);
        check_currency(&mut refused, "currency", &self.currency);
        if let Some(payer) = &self.paid_by_traveler_id
            && !crate::is_id(payer)
        {
            refused.refuse(
                "paidByTravelerId",
                RefusalReason::InvalidFormat,
                "paidByTravelerId must be a valid identifier",
            );
        }
        validate_expense_splits(
            &mut refused,
            self.split_mode,
            self.amount_minor,
            &self.splits,
        );
        check_text(&mut refused, "notes", &self.notes, TRIP_MAX_NOTE_CHARS);
        check_file_ids(&mut refused, &self.file_ids);
        refused.into_result()
    }
}

/// Validates expense split entries against `mode` and `amount_minor`.
pub fn validate_expense_splits(
    refused: &mut Refusals,
    mode: TripExpenseSplitMode,
    amount_minor: i64,
    splits: &[TripExpenseSplitInput],
) {
    if splits.len() > TRIP_MAX_SPLITS_PER_EXPENSE {
        refused.refuse(
            "splits",
            RefusalReason::TooLong,
            format!("at most {TRIP_MAX_SPLITS_PER_EXPENSE} split rows are allowed"),
        );
        return;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut exact_sum: Option<i64> = Some(0);
    for split in splits {
        if !crate::is_id(&split.traveler_id) || !seen.insert(split.traveler_id.as_str()) {
            refused.refuse(
                "splits",
                RefusalReason::Invalid,
                "each split must name a distinct valid travelerId",
            );
            return;
        }
        if !(0..=TRIP_MAX_AMOUNT_MINOR).contains(&split.share_minor) || split.weight <= 0 {
            refused.refuse(
                "splits",
                RefusalReason::Invalid,
                format!(
                    "shareMinor must be between 0 and {TRIP_MAX_AMOUNT_MINOR} and weight must be >= 1"
                ),
            );
            return;
        }
        exact_sum = exact_sum.and_then(|sum| sum.checked_add(split.share_minor));
    }
    match mode {
        TripExpenseSplitMode::AllActiveOnDate => {}
        TripExpenseSplitMode::EqualSelected => {
            if splits.is_empty() {
                refused.refuse(
                    "splits",
                    RefusalReason::Required,
                    "equal_selected requires at least one participant in splits",
                );
            }
        }
        TripExpenseSplitMode::ExactAmounts => {
            if splits.is_empty() {
                refused.refuse(
                    "splits",
                    RefusalReason::Required,
                    "exact_amounts requires participant shares in splits",
                );
            } else if exact_sum != Some(amount_minor) {
                refused.refuse(
                    "splits",
                    RefusalReason::Invalid,
                    "exact_amounts shares must sum to amountMinor",
                );
            }
        }
    }
}

/// Body for `PATCH .../expenses/{expenseId}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TripExpensePatch {
    /// Updated date (`YYYY-MM-DD`).
    #[serde(default)]
    pub expense_date: Option<String>,
    /// Updated category.
    #[serde(default)]
    pub category: Option<TripExpenseCategory>,
    /// Updated title.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 200)]
    pub title: Option<String>,
    /// Updated payer (`Some(None)` clears).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub paid_by_traveler_id: Option<Option<String>>,
    /// Updated amount in minor currency units.
    #[serde(default)]
    #[schema(minimum = 0, maximum = 1_000_000_000_000_000_i64)]
    pub amount_minor: Option<i64>,
    /// Updated currency code.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 8, pattern = "^[A-Za-z]{1,8}$")]
    pub currency: Option<String>,
    /// Updated split mode.
    #[serde(default)]
    pub split_mode: Option<TripExpenseSplitMode>,
    /// Replacement split list.
    #[serde(default)]
    #[schema(max_items = 100)]
    pub splits: Option<Vec<TripExpenseSplitInput>>,
    /// Updated notes.
    #[serde(default)]
    #[schema(max_length = 4000)]
    pub notes: Option<String>,
    /// Updated receipt file IDs.
    #[serde(default)]
    #[schema(max_items = 20)]
    pub file_ids: Option<Vec<String>>,
}

impl TripExpensePatch {
    /// Validates individually supplied patch fields (cross-field split checks run against stored state).
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when any supplied field is invalid.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Some(date) = &self.expense_date {
            check_opt_date(&mut refused, "expenseDate", Some(date));
        }
        if let Some(title) = &self.title {
            check_required_text(&mut refused, "title", title, TRIP_MAX_TITLE_CHARS);
        }
        if let Some(amount) = self.amount_minor {
            check_amount(&mut refused, "amountMinor", amount);
        }
        if let Some(currency) = &self.currency {
            check_currency(&mut refused, "currency", currency);
        }
        if let Some(Some(payer)) = &self.paid_by_traveler_id
            && !crate::is_id(payer)
        {
            refused.refuse(
                "paidByTravelerId",
                RefusalReason::InvalidFormat,
                "paidByTravelerId must be a valid identifier",
            );
        }
        if let Some(notes) = &self.notes {
            check_text(&mut refused, "notes", notes, TRIP_MAX_NOTE_CHARS);
        }
        if let Some(files) = &self.file_ids {
            check_file_ids(&mut refused, files);
        }
        refused.into_result()
    }
}
