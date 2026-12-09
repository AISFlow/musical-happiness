//! `ContainerKind::Trip` HTTP routes: listing, creation with the notes a trip starts
//! with, the trip read whole, its settings and its travelers. Its notes are in
//! `trip_notes`, its expenses in `trip_expenses`, its workbooks in `trip_xlsx`.
//!
//! All routes enter behind [`InTrip`], isolating trips from boards, wikis, courses, and
//! diaries (0% diary access).

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderMap;
use fvoci_model::{
    Container, ContainerKind, ContainerVisibility, MinimumRole, NewTripTraveler, RefusalReason,
    Refusals, TripSettings, TripSettingsUpdate, TripSnapshot, TripTraveler, TripTravelerPatch,
    is_calendar_date,
};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{AcceptLanguage, MemberWorkspaceId, TripId, TripTravelerId};
use super::contract::tag;
use super::workspace::InTrip;
use super::{ApiResult, accept_language, created, decode_object, json_response, no_content};
use crate::app::{App, TripStart};
use crate::error::AppError;

/// The trip's routes, with those of its notes, expenses, workbooks and map.
pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_trips, handle_create_trip))
        .routes(routes!(handle_get_trip))
        .routes(routes!(handle_put_trip_settings))
        .routes(routes!(
            handle_list_trip_travelers,
            handle_create_trip_traveler
        ))
        .routes(routes!(
            handle_patch_trip_traveler,
            handle_delete_trip_traveler
        ))
        .merge(super::trip_expenses::routes())
        .merge(super::trip_notes::routes())
        .merge(super::trip_note_items::routes())
        .merge(super::trip_xlsx::routes())
        .merge(super::trip_geo::routes())
}

fn default_trip_minimum_role() -> MinimumRole {
    MinimumRole::Editor
}

/// Request payload for `POST /api/v1/w/{workspaceId}/trips`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewTrip {
    /// Whether the trip is `open` to workspace workers or `private` to invited members.
    visibility: ContainerVisibility,
    /// Minimum role for members joining an open trip; defaults to `editor`.
    #[serde(default = "default_trip_minimum_role")]
    minimum_role: MinimumRole,
    /// Trip title; defaults to empty.
    #[serde(default)]
    title: String,
    /// Trip description; defaults to empty.
    #[serde(default)]
    description: String,
    /// Trip icon (typically an emoji); defaults to empty.
    #[serde(default)]
    icon: String,
    /// The first day (`YYYY-MM-DD`): the trip starts with a note for each day from it to
    /// `endDate` (at most 90), and with one day without a date when it has none.
    #[serde(default)]
    start_date: Option<String>,
    /// The last day (`YYYY-MM-DD`), on or after `startDate`.
    #[serde(default)]
    end_date: Option<String>,
}

/// Refuses dates that are no days, an end without a start, and an end before the start.
fn check_dates(start: Option<&str>, end: Option<&str>) -> Result<(), AppError> {
    let mut refused = Refusals::new();
    for (field, day) in [("startDate", start), ("endDate", end)] {
        if day.is_some_and(|day| !is_calendar_date(day)) {
            refused.refuse(field, RefusalReason::Invalid, "a date is YYYY-MM-DD");
        }
    }
    match (start, end) {
        (None, Some(_)) => {
            refused.refuse("startDate", RefusalReason::Required, "an end needs a start");
        }
        (Some(start), Some(end)) if end < start => {
            refused.refuse(
                "endDate",
                RefusalReason::Invalid,
                "endDate is on or after startDate",
            );
        }
        _ => {}
    }
    Ok(refused.into_result()?)
}

/// List trips in a workspace
///
/// Returns every `ContainerKind::Trip` container the caller can read in the workspace,
/// ordered by `createdAt` descending, then by `id`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips",
    operation_id = "listTrips",
    tag = tag::TRIPS,
    params(MemberWorkspaceId),
    responses((status = 200, description = "Trips in the workspace.", body = Vec<Container>)),
)]
async fn handle_list_trips(InTrip(ws): InTrip) -> ApiResult {
    let trips = ws
        .app
        .list_trips(&ws.caller.user_id, &ws.workspace_id, ws.role)
        .await?;
    Ok(json_response(&trips))
}

/// Create a trip container
///
/// Creates a `ContainerKind::Trip` container, makes the caller its admin, files it under
/// their default category, initializes `trip_settings` (`allowExternalGeo` defaults to
/// `false` in personal spaces and `true` in shared organizations) with the dates sent,
/// and gives it its starter notes in the caller's language: `개요 · 예약 · 준비` with a
/// checklist, a note for each day (at most 90), and `후보 (Plan B)`. Guests are refused
/// (403).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips",
    operation_id = "createTrip",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, AcceptLanguage),
    request_body = NewTrip,
    responses((status = 201, description = "Created trip container.", body = Container)),
)]
async fn handle_create_trip(InTrip(ws): InTrip, headers: HeaderMap, body: Bytes) -> ApiResult {
    ws.require_container_maker("access denied to create trip")?;
    let NewTrip {
        visibility,
        minimum_role,
        title,
        description,
        icon,
        start_date,
        end_date,
    } = decode_object(&body)?;
    check_dates(start_date.as_deref(), end_date.as_deref())?;
    let trip = Container {
        workspace_id: ws.workspace_id.clone(),
        visibility,
        kind: ContainerKind::Trip,
        minimum_role,
        title,
        description,
        icon,
        ..Container::default()
    };
    let start = TripStart {
        start_date,
        end_date,
        accept_language: accept_language(&headers).map(str::to_owned),
    };
    let trip = ws
        .app
        .create_trip_with_admin(trip, &ws.caller.user_id, start)
        .await?;
    Ok(created(&trip))
}

/// A trip read whole
///
/// Returns the container, settings (with the budget), travelers, the notes with their
/// bodies as last stored, the places the notes name (map links, bare map URLs, decimal
/// and DMS coordinates, in reading order) and each day's offline route, the expenses,
/// the settlement against the budget, and whether the map proxy may be asked: read in
/// one statement. Non-trip containers return 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}",
    operation_id = "getTrip",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    responses((status = 200, description = "The trip read whole.", body = TripSnapshot)),
)]
async fn handle_get_trip(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
) -> ApiResult {
    let snapshot = ws.app.trip_snapshot(&trip_id, &ws.caller.user_id).await?;
    Ok(json_response(&snapshot))
}

/// Update trip settings
///
/// Replaces date range, home/default currencies, exchange rates, the budget,
/// `allowExternalGeo`, and public-link redaction toggles. Requires editor access.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/trips/{tripId}/settings",
    operation_id = "putTripSettings",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    request_body = TripSettingsUpdate,
    responses((status = 200, description = "Updated trip settings.", body = TripSettings)),
)]
async fn handle_put_trip_settings(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let update: TripSettingsUpdate = decode_object(&body)?;
    let saved = ws
        .app
        .put_trip_settings(&trip_id, &ws.caller.user_id, &update)
        .await?;
    Ok(json_response(&saved))
}

/// List trip travelers
///
/// Returns travelers of the trip ordered by `sortOrder` ascending, then by `id`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/travelers",
    operation_id = "listTripTravelers",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    responses((status = 200, description = "Trip travelers.", body = Vec<TripTraveler>)),
)]
async fn handle_list_trip_travelers(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
) -> ApiResult {
    let list = ws
        .app
        .list_trip_travelers(&trip_id, &ws.caller.user_id)
        .await?;
    Ok(json_response(&list))
}

/// Add a traveler to a trip
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/travelers",
    operation_id = "createTripTraveler",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    request_body = NewTripTraveler,
    responses((status = 201, description = "Created traveler.", body = TripTraveler)),
)]
async fn handle_create_trip_traveler(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let input: NewTripTraveler = decode_object(&body)?;
    let saved = ws
        .app
        .create_trip_traveler(&trip_id, &ws.caller.user_id, &input)
        .await?;
    Ok(created(&saved))
}

/// Update a trip traveler
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/trips/{tripId}/travelers/{travelerId}",
    operation_id = "patchTripTraveler",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripTravelerId),
    request_body = TripTravelerPatch,
    responses((status = 200, description = "Updated traveler.", body = TripTraveler)),
)]
async fn handle_patch_trip_traveler(
    InTrip(ws): InTrip,
    Path((_, trip_id, traveler_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let patch: TripTravelerPatch = decode_object(&body)?;
    let saved = ws
        .app
        .patch_trip_traveler(&trip_id, &traveler_id, &ws.caller.user_id, &patch)
        .await?;
    Ok(json_response(&saved))
}

/// Remove a trip traveler
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trips/{tripId}/travelers/{travelerId}",
    operation_id = "deleteTripTraveler",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripTravelerId),
    responses((status = 204, description = "Traveler removed.")),
)]
async fn handle_delete_trip_traveler(
    InTrip(ws): InTrip,
    Path((_, trip_id, traveler_id)): Path<(String, String, String)>,
) -> ApiResult {
    ws.app
        .delete_trip_traveler(&trip_id, &traveler_id, &ws.caller.user_id)
        .await?;
    Ok(no_content())
}
