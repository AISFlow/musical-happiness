//! HTTP routes of a trip's expenses (`/expenses`) and its settlement (`/settlement`).

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{NewTripExpense, TripExpense, TripExpensePatch, TripSettlementSummary};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{MemberWorkspaceId, TripExpenseId, TripId};
use super::contract::tag;
use super::workspace::InTrip;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_trip_expenses,
            handle_create_trip_expense
        ))
        .routes(routes!(
            handle_patch_trip_expense,
            handle_delete_trip_expense
        ))
        .routes(routes!(handle_get_trip_settlement))
}

/// List trip expenses
///
/// Returns multi-currency expenses with split entries ordered by `expenseDate` ascending,
/// then `createdAt`, then `id`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/expenses",
    operation_id = "listTripExpenses",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    responses((status = 200, description = "Trip expenses.", body = Vec<TripExpense>)),
)]
async fn handle_list_trip_expenses(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
) -> ApiResult {
    let list = ws
        .app
        .list_trip_expenses(&trip_id, &ws.caller.user_id)
        .await?;
    Ok(json_response(&list))
}

/// Create a trip expense
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/expenses",
    operation_id = "createTripExpense",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    request_body = NewTripExpense,
    responses((status = 201, description = "Created expense.", body = TripExpense)),
)]
async fn handle_create_trip_expense(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let input: NewTripExpense = decode_object(&body)?;
    let saved = ws
        .app
        .create_trip_expense(&trip_id, &ws.caller.user_id, &input)
        .await?;
    Ok(created(&saved))
}

/// Update a trip expense
///
/// The shares are checked against the amount and the split mode when the patch names
/// `amountMinor`, `splitMode` or `splits` (400 if they do not fit); a patch of the other
/// fields leaves them as they are, so an expense whose sharer was deleted stays editable.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/trips/{tripId}/expenses/{expenseId}",
    operation_id = "patchTripExpense",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripExpenseId),
    request_body = TripExpensePatch,
    responses((status = 200, description = "Updated expense.", body = TripExpense)),
)]
async fn handle_patch_trip_expense(
    InTrip(ws): InTrip,
    Path((_, trip_id, expense_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let patch: TripExpensePatch = decode_object(&body)?;
    let saved = ws
        .app
        .patch_trip_expense(&trip_id, &expense_id, &ws.caller.user_id, &patch)
        .await?;
    Ok(json_response(&saved))
}

/// Delete a trip expense
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trips/{tripId}/expenses/{expenseId}",
    operation_id = "deleteTripExpense",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripExpenseId),
    responses((status = 204, description = "Expense deleted.")),
)]
async fn handle_delete_trip_expense(
    InTrip(ws): InTrip,
    Path((_, trip_id, expense_id)): Path<(String, String, String)>,
) -> ApiResult {
    ws.app
        .delete_trip_expense(&trip_id, &expense_id, &ws.caller.user_id)
        .await?;
    Ok(no_content())
}

/// Compute multi-currency settlement summary
///
/// Aggregates totals by currency, category, and date (accounting for date-active traveler
/// headcount changes) in integer minor units with zero rounding drift, and produces a
/// minimal directed transfer plan.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/settlement",
    operation_id = "getTripSettlement",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    responses((status = 200, description = "Computed settlement summary.", body = TripSettlementSummary)),
)]
async fn handle_get_trip_settlement(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
) -> ApiResult {
    let summary = ws.app.trip_settlement(&trip_id, &ws.caller.user_id).await?;
    Ok(json_response(&summary))
}
