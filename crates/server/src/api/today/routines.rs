//! The routines of a workspace (`/w/{workspaceId}/routines/...`) and the reader's Today
//! of them (`/w/{workspaceId}/today/routines`).
//!
//! These routes are a session's alone, for a member of the workspace who is no guest
//! (404 for anybody else, as for a workspace that is not there): no personal API token
//! takes them, and no webhook or public link reaches a routine. A token reaches its
//! owner's days by the MCP tools `list_routines` and `log_routine` instead. The team's
//! rows are of a shared workspace alone.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderMap;
use fvoci_model::routine::{
    CreateRoutine, PatchRoutine, PutRoutineLog, RoutineList, RoutineParticipants, RoutineView,
    TodayRoutines,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::contract::params::{
    DeviceTimeZone, PeopleWorkspaceId, RoutineFrom, RoutineId, RoutineLogDate, RoutineTo,
    WorkspaceId,
};
use crate::api::contract::tag;
use crate::api::query::QueryParams;
use crate::api::workspace::InWorkspace;
use crate::api::{ApiResult, created, decode_object, device, json_response, no_content};
use crate::app::{App, LogDateIn, RoutineReader};

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct RangeQuery {
    from: String,
    to: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_routines, handle_create_routine))
        .routes(routes!(handle_patch_routine, handle_delete_routine))
        .routes(routes!(handle_put_routine_log, handle_delete_routine_log))
        .routes(routes!(handle_list_routine_participants))
        .routes(routes!(handle_get_today_routines))
}

fn reader(ws: &InWorkspace) -> RoutineReader<'_> {
    RoutineReader {
        workspace_id: &ws.workspace_id,
        user_id: &ws.caller.user_id,
        role: ws.role,
        kind: ws.kind,
    }
}

/// The routines of a workspace
///
/// The workspace's routines, those not archived first by `sortOrder` and then the
/// archived, each with the reader's days from `from` to `to` (by default this ISO week
/// and the 52 before it, to today; at most 371 days), the reader's day of today, their
/// weekly streak (ISO weeks, Monday first, that met the target; this week counted once
/// met, never breaking the streak before) and, in a shared workspace, how many members
/// did it in the last 30 days and today. Today is the day in the reader's time zone, as
/// `getAccountToday` reads it. 404 for a guest.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/routines",
    operation_id = "listRoutines",
    tag = tag::WORKSPACES,
    params(WorkspaceId, RoutineFrom, RoutineTo, DeviceTimeZone),
    responses((status = 200, description = "The routines and the reader's days.", body = RoutineList)),
)]
async fn handle_list_routines(
    ws: InWorkspace,
    headers: HeaderMap,
    QueryParams(query): QueryParams<RangeQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let range = (!query.from.is_empty() || !query.to.is_empty()).then_some((query.from, query.to));
    let list = ws
        .app
        .list_routines(&reader(&ws), &device(&headers), range)
        .await?;
    Ok(json_response(&list))
}

/// Make a routine
///
/// Makes a habit (`check`) or a metric in the workspace, last of its routines. A
/// workspace has at most 100 routines that are not archived, 500 in all (400, member
/// `routines`). 404 for a guest.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/routines",
    operation_id = "createRoutine",
    tag = tag::WORKSPACES,
    params(WorkspaceId, DeviceTimeZone),
    request_body = CreateRoutine,
    responses((status = 201, description = "The routine made.", body = RoutineView)),
)]
async fn handle_create_routine(ws: InWorkspace, headers: HeaderMap, body: Bytes) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let request: CreateRoutine = decode_object(&body)?;
    let view = ws
        .app
        .create_routine(&reader(&ws), &device(&headers), &request)
        .await?;
    Ok(created(&view))
}

/// Change a routine
///
/// Changes what the body names of a routine; what it counts (`kind`) stays. Its maker
/// changes it, an admin of the workspace, or the owner of the space (403 for anybody
/// else). `archived` archives it or brings it back, within the workspace's cap. Answers
/// the routine with the reader's streak and their day of today alone in `logs`.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/routines/{routineId}",
    operation_id = "patchRoutine",
    tag = tag::WORKSPACES,
    params(WorkspaceId, RoutineId, DeviceTimeZone),
    request_body = PatchRoutine,
    responses((status = 200, description = "The routine as changed.", body = RoutineView)),
)]
async fn handle_patch_routine(
    ws: InWorkspace,
    Path((_, routine_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let patch: PatchRoutine = decode_object(&body)?;
    let view = ws
        .app
        .patch_routine(&reader(&ws), &device(&headers), &routine_id, &patch)
        .await?;
    Ok(json_response(&view))
}

/// Take a routine away
///
/// Takes the routine away for good, with every member's days of it. Who may change it
/// may take it away (403 for anybody else).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/routines/{routineId}",
    operation_id = "deleteRoutine",
    tag = tag::WORKSPACES,
    params(WorkspaceId, RoutineId),
    responses((status = 204, description = "The routine was taken away.")),
)]
async fn handle_delete_routine(
    ws: InWorkspace,
    Path((_, routine_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    ws.app.delete_routine(&reader(&ws), &routine_id).await?;
    Ok(no_content())
}

/// Write my day of a routine
///
/// Writes the reader's value and note of `logDate` for a routine that is not archived,
/// the same however often it is sent: a habit's day is `1` (checked) or `0`; `0` takes
/// the day away. `logDate` is today or one of the 13 days before it, in the reader's
/// time zone (400 otherwise). Answers the routine with that day alone in `logs` and the
/// streak as it is now.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/routines/{routineId}/logs/{logDate}",
    operation_id = "putRoutineLog",
    tag = tag::WORKSPACES,
    params(WorkspaceId, RoutineId, RoutineLogDate, DeviceTimeZone),
    request_body = PutRoutineLog,
    responses((status = 200, description = "The routine with the day written.", body = RoutineView)),
)]
async fn handle_put_routine_log(
    ws: InWorkspace,
    Path((_, routine_id, date)): Path<(String, String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let request: PutRoutineLog = decode_object(&body)?;
    let view = ws
        .app
        .put_routine_day(
            &reader(&ws),
            &device(&headers),
            (&routine_id, &date, LogDateIn::Path),
            Some(&request),
        )
        .await?;
    Ok(json_response(&view))
}

/// Take my day of a routine away
///
/// Unchecks the reader's `logDate` of a routine, its note with it, as a value of `0`
/// does; a day there is not is no error. Answers as `putRoutineLog`.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/routines/{routineId}/logs/{logDate}",
    operation_id = "deleteRoutineLog",
    tag = tag::WORKSPACES,
    params(WorkspaceId, RoutineId, RoutineLogDate, DeviceTimeZone),
    responses((status = 200, description = "The routine without the day.", body = RoutineView)),
)]
async fn handle_delete_routine_log(
    ws: InWorkspace,
    Path((_, routine_id, date)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let view = ws
        .app
        .put_routine_day(
            &reader(&ws),
            &device(&headers),
            (&routine_id, &date, LogDateIn::Path),
            None,
        )
        .await?;
    Ok(json_response(&view))
}

/// Who of the team does a routine
///
/// The members of a shared workspace, no guests, who logged the routine in the last 30
/// days, the most recently active first (at most 200): each one's values of those days,
/// the days of this ISO week done, and whether today is. No notes. 404 in a user's own
/// space and for a guest.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/routines/{routineId}/participants",
    operation_id = "listRoutineParticipants",
    tag = tag::WORKSPACES,
    params(PeopleWorkspaceId, RoutineId, DeviceTimeZone),
    responses((status = 200, description = "The team's rows.", body = RoutineParticipants)),
)]
async fn handle_list_routine_participants(
    ws: InWorkspace,
    Path((_, routine_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    let ws = ws.require_people()?;
    let rows = ws
        .app
        .routine_participants(&reader(&ws), &device(&headers), &routine_id)
        .await?;
    Ok(json_response(&rows))
}

/// My routines of today
///
/// The workspace's routines that are not archived, by `sortOrder`, each with the
/// reader's value of today, the days of this ISO week done and the weekly streak: what
/// Today shows to check in with one tap. Empty for a workspace without routines. 404
/// for a guest.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/today/routines",
    operation_id = "getTodayRoutines",
    tag = tag::WORKSPACES,
    params(WorkspaceId, DeviceTimeZone),
    responses((status = 200, description = "Today's routines.", body = TodayRoutines)),
)]
async fn handle_get_today_routines(ws: InWorkspace, headers: HeaderMap) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let today = ws
        .app
        .today_routines(&reader(&ws), &device(&headers))
        .await?;
    Ok(json_response(&today))
}
