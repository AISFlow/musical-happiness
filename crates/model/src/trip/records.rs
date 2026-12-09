//! Stored records and closed enums of a trip: its settings, travelers and expenses, and
//! what kind of section each of its notes is.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Error returned when parsing an invalid wire/database string for a Trip enum.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{value:?} is not a valid {kind}")]
pub struct ParseTripEnumError {
    /// Name of the enum being parsed.
    pub kind: &'static str,
    /// The unrecognized input string.
    pub value: String,
}

macro_rules! trip_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident ($kind_name:literal) {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $wire:literal,
            )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl $name {
            /// Every variant in contract order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Wire and database text representation.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = ParseTripEnumError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($wire => Ok(Self::$variant),)+
                    other => Err(ParseTripEnumError {
                        kind: $kind_name,
                        value: other.to_owned(),
                    }),
                }
            }
        }
    };
}

trip_enum! {
    /// How one travels a leg: what an offline estimate and a computed route are for.
    #[derive(Default)]
    pub enum TripTransitMode ("trip transit mode") {
        /// Private or rental car.
        Drive => "drive",
        /// Walking leg.
        Walk => "walk",
        /// Public transit (train, subway, bus).
        Transit => "transit",
        /// Commercial or charter flight.
        Flight => "flight",
        /// Boat or ferry crossing.
        Ferry => "ferry",
        /// No transit leg.
        #[default]
        None => "none",
    }
}

trip_enum! {
    /// Spending category for a trip expense on Tab 3.
    #[derive(Default)]
    pub enum TripExpenseCategory ("trip expense category") {
        /// Accommodation and lodging.
        Lodging => "lodging",
        /// Flights, fuel, parking, transit, rental cars.
        Transport => "transport",
        /// Meals, groceries, cafes.
        Food => "food",
        /// Museum, park, and tour tickets.
        Tickets => "tickets",
        /// Souvenirs and supplies.
        Shopping => "shopping",
        /// Travel insurance and visas.
        Insurance => "insurance",
        /// Miscellaneous trip spending.
        #[default]
        Other => "other",
    }
}

trip_enum! {
    /// How an expense is divided across travelers.
    #[derive(Default)]
    pub enum TripExpenseSplitMode ("trip expense split mode") {
        /// Divided equally among all travelers active on `expenseDate`.
        #[default]
        AllActiveOnDate => "all_active_on_date",
        /// Divided equally among the explicitly listed `splits` travelers.
        EqualSelected => "equal_selected",
        /// Divided by explicit minor-unit `shareMinor` entries in `splits`.
        ExactAmounts => "exact_amounts",
    }
}

trip_enum! {
    /// What a note of a trip is: the trip's overview, one day of it, or its Plan B
    /// candidates. Kept in the note's fields (`tripSectionKind`).
    #[derive(Default)]
    pub enum TripSectionKind ("trip section kind") {
        /// The overview: bookings, preparation and anything of the whole trip.
        #[default]
        Overview => "overview",
        /// One day of the trip, usually with its `dayDate`.
        Day => "day",
        /// Candidate places and fallbacks (Plan B), never part of a day's route.
        PlanB => "plan_b",
    }
}

/// Trip-wide settings (`trip_settings`), one row per Trip container.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripSettings {
    /// Trip container identifier.
    pub container_id: String,
    /// Optional trip start date (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
    /// Optional trip end date (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    /// Home / settlement currency code (e.g. `"KRW"`).
    pub home_currency: String,
    /// Default spending currency code for new expenses (e.g. `"USD"`).
    pub default_trip_currency: String,
    /// Map of currency code -> 1 unit of that currency in home major units (e.g. `{"USD": 1380.0}`).
    pub exchange_rates: BTreeMap<String, f64>,
    /// The whole trip's budget in minor units of `homeCurrency`, if one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_home_minor: Option<i64>,
    /// Whether external Google Maps API proxy calls are permitted for this trip.
    /// Defaults to `false` in `OrgKind::Personal` and `true` in `OrgKind::Shared`.
    pub allow_external_geo: bool,
    /// When `true`, public links omit the expenses and the settlement.
    pub share_hide_expenses: bool,
    /// When `true` (the default), public links show the day notes and their places but
    /// not the overview note, the files and images of any note, or expense notes and
    /// receipts.
    pub share_hide_sensitive_notes: bool,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

impl Default for TripSettings {
    fn default() -> Self {
        Self {
            container_id: String::new(),
            start_date: None,
            end_date: None,
            home_currency: "KRW".to_owned(),
            default_trip_currency: "USD".to_owned(),
            exchange_rates: BTreeMap::new(),
            budget_home_minor: None,
            allow_external_geo: false,
            share_hide_expenses: false,
            share_hide_sensitive_notes: true,
            updated_at: 0,
        }
    }
}

/// One traveler participating in all or part of a trip (`trip_travelers`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripTraveler {
    /// Traveler identifier.
    pub id: String,
    /// Owning trip container identifier.
    pub container_id: String,
    /// Display order (ascending).
    pub sort_order: i32,
    /// Display name (used in expenses, tasks, and packing assignments).
    pub name: String,
    /// Optional linked fvoci user identifier; omitted on public links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Optional role label (e.g. `"driver"`, `"organizer"`, `"companion"`).
    pub role: String,
    /// Optional first active date (`YYYY-MM-DD`) for mid-trip joiners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_from: Option<String>,
    /// Optional last active date (`YYYY-MM-DD`) for early departures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_until: Option<String>,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// One explicit split participant on an expense (`trip_expense_splits`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripExpenseSplit {
    /// Traveler identifier.
    pub traveler_id: String,
    /// Explicit share in the expense's minor units (used by `exact_amounts`).
    pub share_minor: i64,
    /// Optional integer weight (defaults to 1).
    pub weight: i32,
}

/// One trip expense on Tab 3 (`trip_expenses`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripExpense {
    /// Expense identifier.
    pub id: String,
    /// Owning trip container identifier.
    pub container_id: String,
    /// Calendar date of the expense (`YYYY-MM-DD`).
    pub expense_date: String,
    /// Spending category.
    pub category: TripExpenseCategory,
    /// Expense description.
    pub title: String,
    /// Traveler who paid; `None` if unassigned or deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_by_traveler_id: Option<String>,
    /// Expense total in minor currency units (`>= 0`).
    pub amount_minor: i64,
    /// ISO 4217 currency code (e.g. `"USD"`, `"KRW"`).
    pub currency: String,
    /// How the expense is divided among travelers.
    pub split_mode: TripExpenseSplitMode,
    /// Explicit split entries (required for `equal_selected` and `exact_amounts`).
    pub splits: Vec<TripExpenseSplit>,
    /// Additional expense note.
    pub notes: String,
    /// Attached receipt file IDs (`containers/{id}/files`).
    pub file_ids: Vec<String>,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}
