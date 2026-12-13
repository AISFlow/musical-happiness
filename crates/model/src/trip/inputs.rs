//! Request bodies for a trip's settings and travelers.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::records::TripSettings;
use super::validation::{
    TRIP_MAX_AMOUNT_MINOR, TRIP_MAX_SHORT_CHARS, TRIP_MAX_TITLE_CHARS, check_currency,
    check_opt_date, check_required_text, check_sort_order, check_text,
};
use crate::date_value::is_calendar_date;
use crate::refusal::{RefusalReason, Refusals};

/// Body for `PUT /api/v1/w/{workspaceId}/trips/{tripId}/settings`.
///
/// Omitted fields preserve their current stored values; passing `null` (or `""` for
/// `startDate`/`endDate`) clears `startDate`, `endDate`, or `budgetHomeMinor`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TripSettingsUpdate {
    /// Optional trip start date (`YYYY-MM-DD`; `null` or `""` clears it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub start_date: Option<Option<String>>,
    /// Optional trip end date (`YYYY-MM-DD`; `null` or `""` clears it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub end_date: Option<Option<String>>,
    /// Home settlement currency code (e.g. `"KRW"`). A change of it on a trip with a
    /// budget says `budgetHomeMinor` too, in the new currency or `null` (400 otherwise).
    #[serde(default)]
    #[schema(min_length = 1, max_length = 8, pattern = "^[A-Za-z]{1,8}$")]
    pub home_currency: Option<String>,
    /// Default spending currency code (e.g. `"USD"`).
    #[serde(default)]
    #[schema(min_length = 1, max_length = 8, pattern = "^[A-Za-z]{1,8}$")]
    pub default_trip_currency: Option<String>,
    /// Exchange rates to home currency major units (`{"USD": 1380.0}`).
    #[serde(default)]
    pub exchange_rates: Option<BTreeMap<String, f64>>,
    /// The whole trip's budget in minor units of the home currency (`Some(None)`, sent as
    /// `null`, clears it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<i64>, minimum = 0, maximum = 1_000_000_000_000_000_i64)]
    pub budget_home_minor: Option<Option<i64>>,
    /// Whether external Google Maps API proxy calls are allowed for this trip.
    #[serde(default)]
    pub allow_external_geo: Option<bool>,
    /// Whether public share links hide expenses and settlement.
    #[serde(default)]
    pub share_hide_expenses: Option<bool>,
    /// Whether public share links redact sensitive notes, confirmations, and contacts.
    #[serde(default)]
    pub share_hide_sensitive_notes: Option<bool>,
}

impl TripSettingsUpdate {
    /// Validates dates, currency codes, exchange rates, and the budget.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when any field violates its constraints.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        let start = self
            .start_date
            .as_ref()
            .and_then(Option::as_deref)
            .filter(|s| !s.is_empty());
        let end = self
            .end_date
            .as_ref()
            .and_then(Option::as_deref)
            .filter(|s| !s.is_empty());
        check_opt_date(&mut refused, "startDate", start);
        check_opt_date(&mut refused, "endDate", end);
        if let (Some(start), Some(end)) = (start, end)
            && is_calendar_date(start)
            && is_calendar_date(end)
            && end < start
        {
            refused.refuse(
                "endDate",
                RefusalReason::Invalid,
                "endDate must be on or after startDate",
            );
        }
        if let Some(home) = &self.home_currency {
            check_currency(&mut refused, "homeCurrency", home);
        }
        if let Some(default_cur) = &self.default_trip_currency {
            check_currency(&mut refused, "defaultTripCurrency", default_cur);
        }
        if let Some(rates) = &self.exchange_rates {
            for (code, rate) in rates {
                check_currency(&mut refused, "exchangeRates", code);
                if !rate.is_finite() || *rate <= 0.0 || *rate > 1_000_000_000.0 {
                    refused.refuse(
                        "exchangeRates",
                        RefusalReason::Invalid,
                        "each exchange rate must be a finite positive number",
                    );
                    break;
                }
            }
        }
        if let Some(Some(budget)) = self.budget_home_minor
            && !(0..=TRIP_MAX_AMOUNT_MINOR).contains(&budget)
        {
            refused.refuse(
                "budgetHomeMinor",
                RefusalReason::Invalid,
                format!("budgetHomeMinor must be between 0 and {TRIP_MAX_AMOUNT_MINOR}"),
            );
        }
        refused.into_result()
    }

    /// Refuses a change of the home currency from `current`'s that says no budget while
    /// `current` has one: the budget is a number of minor units of the home currency,
    /// and kept under another currency it would be another amount (`100000` KRW read as
    /// `1000.00` USD). Such a change says the budget in the new currency, or `null`.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] on `budgetHomeMinor` for a change of the home currency of a
    /// trip with a budget that leaves `budgetHomeMinor` out.
    pub fn check_budget_currency(&self, current: &TripSettings) -> Result<(), Refusals> {
        let changes_home = self
            .home_currency
            .as_deref()
            .is_some_and(|code| !code.trim().eq_ignore_ascii_case(&current.home_currency));
        let mut refused = Refusals::new();
        if changes_home && current.budget_home_minor.is_some() && self.budget_home_minor.is_none() {
            refused.refuse(
                "budgetHomeMinor",
                RefusalReason::Required,
                "budgetHomeMinor must be given in the new homeCurrency, or null, when \
                 homeCurrency changes on a trip with a budget",
            );
        }
        refused.into_result()
    }
}

/// Body for `POST .../travelers`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTripTraveler {
    /// Traveler display name.
    #[schema(min_length = 1, max_length = 200)]
    pub name: String,
    /// Optional display order.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000, maximum = 1_000_000_000)]
    pub sort_order: i32,
    /// Optional linked fvoci user identifier.
    #[serde(default)]
    pub user_id: Option<String>,
    /// Optional role label.
    #[serde(default)]
    #[schema(max_length = 120)]
    pub role: String,
    /// Optional inclusive start date (`YYYY-MM-DD`).
    #[serde(default)]
    pub active_from: Option<String>,
    /// Optional inclusive end date (`YYYY-MM-DD`).
    #[serde(default)]
    pub active_until: Option<String>,
}

impl NewTripTraveler {
    /// Validates traveler fields and active date bounds.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when any field is invalid.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        check_required_text(&mut refused, "name", &self.name, TRIP_MAX_TITLE_CHARS);
        check_text(&mut refused, "role", &self.role, TRIP_MAX_SHORT_CHARS);
        check_opt_date(&mut refused, "activeFrom", self.active_from.as_deref());
        check_opt_date(&mut refused, "activeUntil", self.active_until.as_deref());
        if let (Some(from), Some(until)) = (&self.active_from, &self.active_until)
            && is_calendar_date(from)
            && is_calendar_date(until)
            && until < from
        {
            refused.refuse(
                "activeUntil",
                RefusalReason::Invalid,
                "activeUntil must be on or after activeFrom",
            );
        }
        if let Some(uid) = &self.user_id
            && !crate::is_id(uid)
        {
            refused.refuse(
                "userId",
                RefusalReason::InvalidFormat,
                "userId must be a valid identifier",
            );
        }
        check_sort_order(&mut refused, Some(self.sort_order));
        refused.into_result()
    }
}

/// Body for `PATCH .../travelers/{travelerId}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TripTravelerPatch {
    /// Updated display name.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 200)]
    pub name: Option<String>,
    /// Updated sort order.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000, maximum = 1_000_000_000)]
    pub sort_order: Option<i32>,
    /// Updated linked user identifier (`Some(None)` clears).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub user_id: Option<Option<String>>,
    /// Updated role label.
    #[serde(default)]
    #[schema(max_length = 120)]
    pub role: Option<String>,
    /// Updated first active date (`Some(None)` clears).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub active_from: Option<Option<String>>,
    /// Updated last active date (`Some(None)` clears).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub active_until: Option<Option<String>>,
}

impl TripTravelerPatch {
    /// Validates patched traveler fields.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when any supplied field is invalid.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Some(name) = &self.name {
            check_required_text(&mut refused, "name", name, TRIP_MAX_TITLE_CHARS);
        }
        if let Some(role) = &self.role {
            check_text(&mut refused, "role", role, TRIP_MAX_SHORT_CHARS);
        }
        if let Some(from) = &self.active_from {
            check_opt_date(&mut refused, "activeFrom", from.as_deref());
        }
        if let Some(until) = &self.active_until {
            check_opt_date(&mut refused, "activeUntil", until.as_deref());
        }
        if let Some(Some(uid)) = &self.user_id
            && !crate::is_id(uid)
        {
            refused.refuse(
                "userId",
                RefusalReason::InvalidFormat,
                "userId must be a valid identifier",
            );
        }
        check_sort_order(&mut refused, self.sort_order);
        refused.into_result()
    }
}
