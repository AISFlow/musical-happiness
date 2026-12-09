//! HTTP routes of a trip's notes (`/notes`): adding one, changing one, deleting one.
//! A note is a page of the trip: its body is written together in its room
//! (`/api/v1/collab`), its comments and versions are a page's
//! (`/w/{workspaceId}/trips/{tripId}/notes/{noteId}/comments`, `/versions`), and it is
//! read with the trip (`getTrip`).

mod as_page;

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{NewTripNote, TripNote, TripNotePatch};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{MemberWorkspaceId, TripId, TripNoteId};
use super::contract::tag;
use super::items::{ItemOf, TripNoteItem};
use super::workspace::InTrip;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_create_trip_note))
        .routes(routes!(
            handle_get_trip_note,
            handle_patch_trip_note,
            handle_delete_trip_note
        ))
        .merge(as_page::routes())
}

/// One note of a trip
///
/// The note as it is stored, with its body: what its editors type in its room is
/// written to it a little after they stop. For who reads the trip.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}",
    operation_id = "getTripNote",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    responses((status = 200, description = "The note.", body = TripNote)),
)]
async fn handle_get_trip_note(note: ItemOf<TripNoteItem>) -> ApiResult {
    let (_, block) = note
        .reach(ContainerPermission::View, "access denied to trip")
        .await?;
    Ok(json_response(&TripNote::from(block)))
}

/// Add a note to a trip
///
/// Adds a note of the section `sectionKind` (`overview`, `day` or `plan_b`; `day` when
/// left out) with an optional `dayDate`, right after the note `after` names (empty for
/// the first place; last when left out). A trip holds at most 200 notes. Requires editor
/// access.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trips/{tripId}/notes",
    operation_id = "createTripNote",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId),
    request_body = NewTripNote,
    responses((status = 201, description = "The note that was added.", body = TripNote)),
)]
async fn handle_create_trip_note(
    InTrip(ws): InTrip,
    Path((_, trip_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let new: NewTripNote = decode_object(&body)?;
    let note = ws
        .app
        .create_trip_note(&trip_id, &ws.caller.user_id, &new)
        .await?;
    Ok(created(&note))
}

/// Change a note of a trip
///
/// Changes its title, section and day, moves it right after the note `after` names, or
/// writes its whole body: a body is sent with `readAt`, the `updatedAt` it was read at,
/// and is refused with 409 if the note changed since. What its editors typed is written
/// first, and they are sent the new body. Requires editor access.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}",
    operation_id = "patchTripNote",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    request_body = TripNotePatch,
    responses((status = 200, description = "The note as it is now.", body = TripNote)),
)]
async fn handle_patch_trip_note(
    InTrip(ws): InTrip,
    Path((_, trip_id, note_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let patch: TripNotePatch = decode_object(&body)?;
    let note = ws
        .app
        .patch_trip_note(&trip_id, &note_id, &ws.caller.user_id, patch)
        .await?;
    Ok(json_response(&note))
}

/// Delete a note of a trip
///
/// Moves the note, with the comments on it, to the trip's trash. Requires editor access.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trips/{tripId}/notes/{noteId}",
    operation_id = "deleteTripNote",
    tag = tag::TRIPS,
    params(MemberWorkspaceId, TripId, TripNoteId),
    responses((status = 204, description = "The note is in the trash.")),
)]
async fn handle_delete_trip_note(
    InTrip(ws): InTrip,
    Path((_, trip_id, note_id)): Path<(String, String, String)>,
) -> ApiResult {
    ws.app
        .delete_trip_note(&trip_id, &note_id, &ws.caller.user_id)
        .await?;
    Ok(no_content())
}
