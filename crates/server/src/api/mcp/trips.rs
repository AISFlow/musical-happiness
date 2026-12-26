//! MCP tools for trips (`ContainerKind::Trip`): the trips of a workspace, one read with
//! its notes in Markdown, the places they name, its travelers, expenses and who owes
//! whom, and a note changed. The expenses are written in `expenses`.
//!
//! They enter by [`enter_trips`], the one door by which a token reaches a trip: the
//! routes of a trip stay closed to tokens, as they may ask the map service. Nothing
//! here asks it: the places are read from what the notes say.

mod currency;
mod expenses;
mod notes;

use std::collections::BTreeMap;

use fvoci_model::{
    ApiTokenScope, Container, TripCategoryTotal, TripCurrencyTotal, TripNotePlace,
    TripSettlementSummary, TripSettlementTransfer, TripTraveler, TripTravelerBalance,
    compute_trip_settlement,
};
use fvoci_store::trips::TripRecords;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use self::currency::home_digits;
use self::expenses::{ReadExpense, expenses_page};
pub(super) use self::expenses::{SaveTripExpenseArguments, save_trip_expense};
use self::notes::{Bodies, ReadNote, ReadNotes, read_notes};
pub(super) use self::notes::{SaveTripNoteArguments, save_trip_note};
use super::reads::{from_one, to_json};
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter_trips};
use crate::app::{App, Caller};

/// How many trips a page of `list_trips` holds unless told, and at most.
const TRIPS_GIVEN: u32 = 20;
const TRIPS_GIVEN_MAX: u32 = 50;

/// Arguments for `list_trips`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListTripsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The page, from 1.
    #[serde(default)]
    #[schema(minimum = 1)]
    page: Option<u32>,
    /// How many trips a page holds (1 to 50; 20 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 50)]
    limit: Option<u32>,
}

/// Arguments for `get_trip`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetTripArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The trip (`list_trips`).
    trip_id: String,
    /// Only this note and the places it names; every note if left out.
    #[serde(default)]
    note_id: Option<String>,
    /// Whether to leave the notes' bodies out: the 32 KiB of text an answer holds then
    /// go to the notes of the expenses, which are after the bodies otherwise.
    #[serde(default)]
    compact: bool,
    /// The page of the expenses, the latest day first, from 1 (200 to a page).
    #[serde(default)]
    #[schema(minimum = 1)]
    expense_page: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedTrips {
    trips: Vec<ListedTrip>,
    page: u32,
    has_more: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedTrip {
    id: String,
    title: String,
    description: String,
    icon: String,
    start_date: Option<String>,
    end_date: Option<String>,
    home_currency: String,
    note_count: u32,
    expense_count: u32,
    updated_at: i64,
}

/// A trip as `get_trip` answers with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadTrip {
    id: String,
    title: String,
    description: String,
    icon: String,
    start_date: Option<String>,
    end_date: Option<String>,
    home_currency: String,
    default_trip_currency: String,
    exchange_rates: BTreeMap<String, f64>,
    notes: Vec<ReadNote>,
    places: Vec<TripNotePlace>,
    places_truncated: bool,
    travelers: Vec<Traveler>,
    expenses: Vec<ReadExpense>,
    expense_page: u32,
    expense_total: usize,
    settlement: Settlement,
}

/// Somebody on a trip.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Traveler {
    id: String,
    name: String,
    role: String,
    user_id: Option<String>,
    active_from: Option<String>,
    active_until: Option<String>,
}

impl From<TripTraveler> for Traveler {
    fn from(traveler: TripTraveler) -> Self {
        Self {
            id: traveler.id,
            name: traveler.name,
            role: traveler.role,
            user_id: traveler.user_id,
            active_from: traveler.active_from,
            active_until: traveler.active_until,
        }
    }
}

/// Who paid, who owes, and what is to be handed over to be even, in minor units of the
/// home currency, whose last `home_minor_digits` digits are its decimals (`null` for a
/// currency that is not counted alike everywhere).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Settlement {
    home_currency: String,
    home_minor_digits: Option<u32>,
    total_home_minor: i64,
    budget_home_minor: Option<i64>,
    remaining_budget_home_minor: Option<i64>,
    totals_by_currency: Vec<TripCurrencyTotal>,
    totals_by_category: Vec<TripCategoryTotal>,
    traveler_balances: Vec<TripTravelerBalance>,
    transfers: Vec<TripSettlementTransfer>,
    unmapped_currencies: Vec<String>,
    unassigned_home_minor: i64,
}

impl From<TripSettlementSummary> for Settlement {
    fn from(summary: TripSettlementSummary) -> Self {
        Self {
            home_minor_digits: home_digits(&summary.home_currency),
            home_currency: summary.home_currency,
            total_home_minor: summary.total_home_minor,
            budget_home_minor: summary.budget_home_minor,
            remaining_budget_home_minor: summary.remaining_budget_home_minor,
            totals_by_currency: summary.totals_by_currency,
            totals_by_category: summary.totals_by_category,
            traveler_balances: summary.traveler_balances,
            transfers: summary.transfers,
            unmapped_currencies: summary.unmapped_currencies,
            unassigned_home_minor: summary.unassigned_home_minor,
        }
    }
}

/// Lists the trips of the workspace the caller reads, the newest first.
pub(super) async fn list_trips(
    app: &App,
    caller: &Caller,
    arguments: ListTripsArguments,
) -> Result<McpPayload, ToolError> {
    let limit = arguments.limit.unwrap_or(TRIPS_GIVEN);
    if !(1..=TRIPS_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 50"));
    }
    let page = from_one(arguments.page)?.unwrap_or(0);
    let ws = enter_trips(app, caller, &arguments.workspace_id, ApiTokenScope::Read).await?;
    let skipped = u64::from(page) * u64::from(limit);
    let reader = (ws.caller.user_id.as_str(), ws.role);
    let (trips, has_more) = ws
        .app
        .trips_in_short(reader, &ws.workspace_id, (skipped, limit))
        .await?;
    let trips = trips.into_iter().map(|trip| ListedTrip {
        id: trip.container.id,
        title: trip.container.title,
        description: trip.container.description,
        icon: trip.container.icon,
        start_date: trip.start_date,
        end_date: trip.end_date,
        home_currency: trip.home_currency,
        note_count: trip.notes,
        expense_count: trip.expenses,
        updated_at: trip.container.updated_at,
    });
    Ok(to_json(&ListedTrips {
        trips: trips.collect(),
        page: page + 1,
        has_more,
    })?)
}

/// `count` as an index into what is in memory, which is never longer than one holds.
fn index(count: u32) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}

/// How many are before the page `page`, from 0, of `size` each.
fn page_start(page: u32, size: u32) -> usize {
    index(page).saturating_mul(index(size))
}

/// Reads a trip: its notes, places, travelers, a page of its expenses and who owes whom.
pub(super) async fn get_trip(
    app: &App,
    caller: &Caller,
    arguments: GetTripArguments,
) -> Result<McpPayload, ToolError> {
    let expense_page = from_one(arguments.expense_page)?.unwrap_or(0);
    let ws = enter_trips(app, caller, &arguments.workspace_id, ApiTokenScope::Read).await?;
    let trip_id = arguments.trip_id.as_str();
    let (trip, records) = ws.app.trip_records_now(trip_id, &ws.caller.user_id).await?;
    let mut budget = TextBudget::new();
    let bodies = if arguments.compact {
        Bodies::LeftOut
    } else {
        Bodies::InMarkdown
    };
    let asked = (trip_id, arguments.note_id.as_deref());
    let notes = read_notes(&ws, asked, bodies, &mut budget).await?;
    let read = read_trip((trip, records), notes, expense_page, &mut budget);
    Ok(to_json(&read)?)
}

/// `trip` as `get_trip` answers with it, `notes` what is given of its notes and `page`
/// of its expenses, their notes cut to what is left of `budget`.
fn read_trip(
    (trip, records): (Container, TripRecords),
    notes: ReadNotes,
    page: u32,
    budget: &mut TextBudget,
) -> ReadTrip {
    let TripRecords {
        settings,
        travelers,
        expenses,
    } = records;
    let settlement = compute_trip_settlement(&settings, &travelers, &expenses);
    ReadTrip {
        id: trip.id,
        title: trip.title,
        description: trip.description,
        icon: trip.icon,
        start_date: settings.start_date,
        end_date: settings.end_date,
        home_currency: settings.home_currency,
        default_trip_currency: settings.default_trip_currency,
        exchange_rates: settings.exchange_rates,
        notes: notes.notes,
        places: notes.places,
        places_truncated: notes.places_truncated,
        travelers: travelers.into_iter().map(Traveler::from).collect(),
        expense_total: expenses.len(),
        expenses: expenses_page(expenses, page, budget),
        expense_page: page + 1,
        settlement: settlement.into(),
    }
}
