//! MCP tools for trips (`ContainerKind::Trip`): the trips of a workspace, one read with
//! its notes in Markdown, the places they name, its travelers, expenses and who owes
//! whom, and a note changed. The expenses are written in `expenses`.
//!
//! They enter by [`enter_trips`], the one door by which a token reaches a trip: the
//! routes of a trip stay closed to tokens, as they may ask the map service. Nothing
//! here asks it: the places are read from what the notes say.

mod expenses;

use std::collections::BTreeMap;

use fvoci_model::{
    ApiTokenScope, BodyChange, TripCategoryTotal, TripCurrencyTotal, TripNote, TripNotePatch,
    TripNotePlace, TripSectionKind, TripSettlementSummary, TripSettlementTransfer, TripSnapshot,
    TripTraveler, TripTravelerBalance, currency_minor_exponent,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use self::expenses::{ReadExpense, expenses_page};
pub(super) use self::expenses::{SaveTripExpenseArguments, save_trip_expense};
use super::done::{Done, READ_AT_ALONE, one_body};
use super::reads::{from_one, to_json};
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter_trips};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// How many trips a page of `list_trips` holds unless told, and at most.
const TRIPS_GIVEN: u32 = 20;
const TRIPS_GIVEN_MAX: u32 = 50;

/// The most places one answer of `get_trip` holds.
const PLACES_GIVEN: usize = 300;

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
    /// Whether to leave the notes' bodies out.
    #[serde(default)]
    compact: bool,
    /// The page of the expenses, the latest day first, from 1 (200 to a page).
    #[serde(default)]
    #[schema(minimum = 1)]
    expense_page: Option<u32>,
}

/// Arguments for `save_trip_note`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SaveTripNoteArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The trip (`list_trips`).
    trip_id: String,
    /// The note to change (`get_trip`).
    note_id: String,
    /// Its new title.
    #[serde(default)]
    title: Option<String>,
    /// Its whole new body in Markdown, sent with `readAt`: refused while people type in
    /// it. Never one that was read cut (`bodyTruncated`).
    #[serde(default)]
    body_markdown: Option<String>,
    /// Markdown to add after the last of its body, keeping what people type.
    #[serde(default)]
    append_markdown: Option<String>,
    /// The `updatedAt` it was read with: refused if it changed since. Needed with
    /// `bodyMarkdown`.
    #[serde(default)]
    read_at: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedTrips {
    trips: Vec<ListedTrip>,
    page: u32,
    total: usize,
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
    note_count: usize,
    expense_count: usize,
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

/// A note of a trip, its body in Markdown unless it was left out.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadNote {
    id: String,
    title: String,
    section_kind: TripSectionKind,
    day_date: Option<String>,
    tasks_total: u32,
    tasks_done: u32,
    updated_at: i64,
    #[serde(flatten)]
    body: Option<ReadBody>,
}

/// The body of a note in Markdown, cut to what the answer holds.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadBody {
    body_markdown: String,
    body_truncated: bool,
    has_complex_blocks: bool,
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
/// home currency, whose last `home_minor_digits` digits are its decimals.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Settlement {
    home_currency: String,
    home_minor_digits: u32,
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
            home_minor_digits: currency_minor_exponent(&summary.home_currency),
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

/// `note` as an agent reads it, its body cut to what is left of `budget`; without one
/// where `budget` is `None`.
async fn read_note(
    ws: &InWorkspace,
    note: TripNote,
    budget: Option<&mut TextBudget>,
) -> Result<ReadNote, AppError> {
    let body = match budget {
        None => None,
        // Nothing would be left of it: it is not read for the people and files it names.
        Some(budget) if budget.is_spent() => Some(ReadBody {
            body_markdown: String::new(),
            body_truncated: note.body.is_some(),
            has_complex_blocks: false,
        }),
        Some(budget) => {
            let written = ws
                .app
                .body_in_markdown(ws.markdown_reader(), &note.trip_id, note.body.as_ref())
                .await?;
            let mut body_markdown = written.markdown;
            let body_truncated = budget.cut(&mut body_markdown);
            Some(ReadBody {
                body_markdown,
                body_truncated,
                has_complex_blocks: !written.complex_blocks.is_empty(),
            })
        }
    };
    Ok(ReadNote {
        id: note.id,
        title: note.title,
        section_kind: note.section_kind,
        day_date: note.day_date,
        tasks_total: note.tasks_total,
        tasks_done: note.tasks_done,
        updated_at: note.updated_at,
        body,
    })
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
    let (trips, total) = ws
        .app
        .trips_in_short(
            (&ws.caller.user_id, ws.role),
            &ws.workspace_id,
            (page_start(page, limit), index(limit)),
        )
        .await?;
    let trips = trips.into_iter().map(|trip| ListedTrip {
        id: trip.container.id,
        title: trip.container.title,
        description: trip.container.description,
        icon: trip.container.icon,
        start_date: trip.settings.start_date,
        end_date: trip.settings.end_date,
        home_currency: trip.settings.home_currency,
        note_count: trip.notes,
        expense_count: trip.expenses,
        updated_at: trip.container.updated_at,
    });
    Ok(to_json(&ListedTrips {
        trips: trips.collect(),
        page: page + 1,
        total,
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
    let mut trip = ws
        .app
        .trip_snapshot_now(&arguments.trip_id, &ws.caller.user_id)
        .await?;
    if let Some(note_id) = &arguments.note_id {
        trip.notes.retain(|note| note.id == *note_id);
        trip.extracted_places
            .retain(|place| place.note_id == *note_id);
        if trip.notes.is_empty() {
            return Err(AppError::not_found("note").into());
        }
    }
    let mut budget = (!arguments.compact).then(TextBudget::new);
    let mut notes = Vec::with_capacity(trip.notes.len());
    for note in std::mem::take(&mut trip.notes) {
        notes.push(read_note(&ws, note, budget.as_mut()).await?);
    }
    Ok(to_json(&read_trip(trip, notes, expense_page))?)
}

/// `trip` as `get_trip` answers with it, `notes` its notes and `page` of its expenses.
fn read_trip(trip: TripSnapshot, notes: Vec<ReadNote>, page: u32) -> ReadTrip {
    let expense_total = trip.expenses.len();
    let mut places = trip.extracted_places;
    let places_truncated = places.len() > PLACES_GIVEN;
    places.truncate(PLACES_GIVEN);
    ReadTrip {
        id: trip.container.id,
        title: trip.container.title,
        description: trip.container.description,
        icon: trip.container.icon,
        start_date: trip.settings.start_date,
        end_date: trip.settings.end_date,
        home_currency: trip.settings.home_currency,
        default_trip_currency: trip.settings.default_trip_currency,
        exchange_rates: trip.settings.exchange_rates,
        notes,
        places,
        places_truncated,
        travelers: trip.travelers.into_iter().map(Traveler::from).collect(),
        expenses: expenses_page(trip.expenses, page),
        expense_page: page + 1,
        expense_total,
        settlement: trip.settlement.into(),
    }
}

/// Changes a note of a trip: its title and whole body first, then what is added.
pub(super) async fn save_trip_note(
    app: &App,
    caller: &Caller,
    arguments: SaveTripNoteArguments,
) -> Result<McpPayload, ToolError> {
    one_body(
        arguments.body_markdown.as_ref(),
        arguments.append_markdown.as_ref(),
    )?;
    let writes_whole = arguments.title.is_some() || arguments.body_markdown.is_some();
    if arguments.read_at.is_some() && !writes_whole {
        return Err(ToolError::arguments(READ_AT_ALONE));
    }
    if arguments.body_markdown.is_some() && arguments.read_at.is_none() {
        return Err(ToolError::arguments(
            "bodyMarkdown is sent with readAt, the updatedAt the note was read with",
        ));
    }
    if !writes_whole && arguments.append_markdown.is_none() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    let ws = enter_trips(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let (trip_id, note_id) = (arguments.trip_id.as_str(), arguments.note_id.as_str());
    ws.app.editing_trip(trip_id, &ws.caller.user_id).await?;
    let note = ws.app.trip_note_of(trip_id, note_id).await?;
    let body = match arguments.body_markdown.as_deref() {
        Some(markdown) => {
            ws.app
                .body_of_markdown_in_container(trip_id, note.body.as_ref(), markdown)
                .await?
        }
        None => BodyChange::Keep,
    };
    // What is added after the other changes is checked before them, so that nothing is
    // changed when it is refused.
    if let Some(markdown) = arguments.append_markdown.as_deref() {
        ws.app
            .markdown_to_append(trip_id, markdown)
            .await
            .map_err(appended)?;
    }
    let mut done = Done::changing(note_id);
    if writes_whole {
        let patch = TripNotePatch {
            title: arguments.title,
            body,
            read_at: arguments.read_at,
            ..TripNotePatch::default()
        };
        ws.app
            .patch_trip_note_by_agent(&ws.caller, (trip_id, note_id), patch)
            .await
            .map_err(|error| error.moved("/body", "/bodyMarkdown"))?;
        done.wrote();
    }
    if let Some(markdown) = arguments.append_markdown.as_deref() {
        ws.app
            .append_markdown(&ws.caller, note_id, trip_id, markdown)
            .await
            .map_err(|error| done.told(appended(error)))?;
        done.wrote();
    }
    done.finish(note_in_markdown(&ws, trip_id, note_id).await)
}

/// `error` of what was added, at the argument it came in.
fn appended(error: AppError) -> AppError {
    error.moved("/markdown", "/appendMarkdown")
}

/// The note as it is after a change of it.
async fn note_in_markdown(
    ws: &InWorkspace,
    trip_id: &str,
    note_id: &str,
) -> Result<McpPayload, AppError> {
    let note = ws.app.trip_note_now(trip_id, note_id).await?;
    to_json(&read_note(ws, note, Some(&mut TextBudget::new())).await?)
}
