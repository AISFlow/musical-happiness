//! What a trip is read as whole: by its members, by a public link, and after an import.

use serde::{Deserialize, Serialize};

use super::notes::TripNote;
use super::records::{TripExpense, TripSettings, TripTraveler};
use crate::geo::TripGeoStatus;
use crate::trip_places::{TripDaySummary, TripNotePlace};
use crate::trip_settlement::TripSettlementSummary;
use crate::{Container, ContainerPermissions, ContainerRole};

/// A trip as its members read it (`GET /api/v1/w/{workspaceId}/trips/{tripId}`): stored
/// trip parts are read in one statement so they reflect the same moment, paired with the
/// caller's effective account permissions and optional join offer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripSnapshot {
    /// The trip's container (`kind == "trip"`).
    pub container: Container,
    /// The trip's dates, currencies, rates, budget and privacy toggles.
    pub settings: TripSettings,
    /// Travelers ordered by `(sortOrder, id)`.
    pub travelers: Vec<TripTraveler>,
    /// The notes, in their order, with their bodies as last stored.
    pub notes: Vec<TripNote>,
    /// The places the notes name, note by note in reading order.
    pub extracted_places: Vec<TripNotePlace>,
    /// Each day's note: its places, legs, distance and time, estimated offline.
    pub day_summaries: Vec<TripDaySummary>,
    /// Expenses ordered by `(expenseDate, createdAt, id)`.
    pub expenses: Vec<TripExpense>,
    /// Totals per currency, category and day, the budget, each traveler's balance and the
    /// transfers that settle them, made by the largest debtor paying the largest creditor
    /// first.
    pub settlement: TripSettlementSummary,
    /// Whether this trip may ask the server's map proxy, and with which key.
    pub geo_status: TripGeoStatus,
    /// What the caller's account grant currently allows on this trip (API-token route
    /// scopes remain enforced per endpoint).
    pub permissions: ContainerPermissions,
    /// What joining this open trip would grant the caller; omitted when already a member
    /// or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_permissions: Option<ContainerPermissions>,
    /// The role joining this open trip would grant the caller; omitted when already a
    /// member or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_role: Option<ContainerRole>,
}

/// A trip as a public link shows it (`GET /api/v1/shared/{containerId}/trip`): no user's
/// identifier, no external map request, and what the trip's settings hide
/// (`shareHideExpenses`, `shareHideSensitiveNotes`) left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SharedTripSnapshot {
    /// The container, without its workspace and who made and changed it.
    pub container: Container,
    /// The trip's settings.
    pub settings: TripSettings,
    /// Travelers, never with their `userId`.
    pub travelers: Vec<TripTraveler>,
    /// The notes the link shows, without who wrote them. With `shareHideSensitiveNotes`,
    /// the overview is left out and the files and images of every note are taken out.
    pub notes: Vec<TripNote>,
    /// The places of the notes shown.
    pub extracted_places: Vec<TripNotePlace>,
    /// Each day's note shown: its places, legs, distance and time.
    pub day_summaries: Vec<TripDaySummary>,
    /// Expenses; empty with `shareHideExpenses`, and without their notes and receipts
    /// with `shareHideSensitiveNotes`.
    pub expenses: Vec<TripExpense>,
    /// The settlement; left out with `shareHideExpenses`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement: Option<TripSettlementSummary>,
}

/// What an `.xlsx` workbook brought into a trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripImportCounts {
    /// Travelers written.
    pub travelers: usize,
    /// Notes written: the overview, the days and the Plan B the rows name.
    pub notes: usize,
    /// Lines written into the notes.
    pub lines: usize,
    /// Expenses written.
    pub expenses: usize,
}

/// What `importTripXlsx` and `replaceTripFromXlsx` answer with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TripImportResult {
    /// The trip the workbook was written into.
    pub container: Container,
    /// What was written.
    pub counts: TripImportCounts,
    /// Rows that were left out and why, as `sheet row: reason`.
    pub warnings: Vec<String>,
}
