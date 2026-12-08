//! The goals of a workspace (OKR), their key results and weekly check-ins, under
//! `/w/{workspaceId}/goals`.
//!
//! Every route takes a session alone and a member who is no guest: a guest is told the
//! workspace is not there, as anybody else is. A key result that reads a board or the
//! owner's time is read live only by whoever reads its source.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::goal::{
    CHECKIN_PAGE_DEFAULT, CHECKIN_PAGE_MAX, CheckinCursor, CreateGoal, CreateGoalCheckin,
    CreateKeyResult, GOAL_SEARCH_MAX_CHARS, GoalCheckinPage, GoalDetail, GoalFilter, GoalList,
    GoalStatus, GoalView, KeyResultView, PatchGoal, PatchKeyResult, PostedGoalCheckin,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    GoalCheckinCursor, GoalCheckinId, GoalCheckinLimit, GoalId, GoalIncludeArchived,
    GoalKeyResultId, GoalPeriod, GoalSearch, GoalStatusFilter, MemberWorkspaceId,
};
use super::contract::tag;
use super::query::QueryParams;
use super::workspace::{InLinked, InWorkspace};
use super::{ApiResult, TRUE, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::error::AppError;

/// The words of a search of the goals, at most.
const SEARCH_WORDS_MAX: usize = 8;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ListGoalsQuery {
    period: String,
    status: String,
    include_archived: String,
    q: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct CheckinsQuery {
    cursor: String,
    limit: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_goals, handle_create_goal))
        .routes(routes!(
            handle_get_goal,
            handle_patch_goal,
            handle_delete_goal
        ))
        .routes(routes!(handle_create_key_result))
        .routes(routes!(handle_patch_key_result, handle_delete_key_result))
        .routes(routes!(handle_list_checkins, handle_create_checkin))
        .routes(routes!(handle_delete_checkin))
}

/// The workspace for one who works in it, reaching boards, wikis, courses and trips and
/// never a diary: a guest is told it is not there.
fn worker(wall: InLinked) -> Result<InWorkspace, AppError> {
    InWorkspace::from(wall).require_no_guest()
}

fn list_filter(query: ListGoalsQuery) -> Result<GoalFilter, AppError> {
    let status =
        match query.status.as_str() {
            "" => None,
            word => Some(word.parse::<GoalStatus>().map_err(|error| {
                AppError::bad_request(error.to_string()).with_parameter("status")
            })?),
        };
    let include_archived = match query.include_archived.as_str() {
        "" | "false" => false,
        TRUE => true,
        _ => {
            return Err(AppError::bad_request("includeArchived is true or false")
                .with_parameter("includeArchived"));
        }
    };
    if query.q.chars().count() > GOAL_SEARCH_MAX_CHARS {
        return Err(AppError::bad_request("q is at most 200 characters").with_parameter("q"));
    }
    let words: Vec<String> = query.q.split_whitespace().map(str::to_owned).collect();
    if words.len() > SEARCH_WORDS_MAX {
        return Err(AppError::bad_request("q has at most 8 words").with_parameter("q"));
    }
    Ok(GoalFilter {
        period: Some(query.period).filter(|period| !period.is_empty()),
        status,
        include_archived,
        words,
    })
}

/// List the goals of a workspace
///
/// Returns the goals not archived (and with `includeArchived` the archived ones after
/// them), each with its key results, weighted progress, latest check-in and whether it
/// asks for this week's; the period labels in use; and how many goals are under way of
/// the 200 a workspace keeps. A key result read from a board or time the caller does not
/// read shows the value last synced, without the source (`sourceReadable: false`).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/goals",
    operation_id = "listGoals",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalPeriod, GoalStatusFilter, GoalIncludeArchived, GoalSearch),
    responses((status = 200, description = "The goals of the workspace.", body = GoalList)),
)]
async fn handle_list_goals(
    wall: InLinked,
    QueryParams(query): QueryParams<ListGoalsQuery>,
) -> ApiResult {
    let ws = worker(wall)?;
    let filter = list_filter(query)?;
    let list = ws
        .app
        .list_goals(&ws.workspace_id, (&ws.caller.user_id, ws.role), &filter)
        .await?;
    Ok(json_response(&list))
}

/// Make a goal
///
/// Makes a goal of the workspace, owned by the caller unless `ownerUserId` names another
/// member who is no guest, aligned under `parentGoalId` if given (a goal at the top: two
/// levels at most). A workspace keeps 200 goals under way.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/goals",
    operation_id = "createGoal",
    tag = tag::GOALS,
    params(MemberWorkspaceId),
    request_body = CreateGoal,
    responses((status = 201, description = "The goal made.", body = GoalView)),
)]
async fn handle_create_goal(wall: InLinked, body: Bytes) -> ApiResult {
    let ws = worker(wall)?;
    let new = decode_object::<CreateGoal>(&body)?.check_request()?;
    let goal = ws
        .app
        .create_goal(&ws.workspace_id, &ws.caller.user_id, &new)
        .await?;
    Ok(created(&goal))
}

/// Read a goal
///
/// Returns one goal as the list shows it, with the goals aligned under it and the
/// progress and light of its latest check-ins, oldest first, for a sparkline.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/goals/{goalId}",
    operation_id = "getGoal",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId),
    responses((status = 200, description = "The goal.", body = GoalDetail)),
)]
async fn handle_get_goal(wall: InLinked, Path((_, goal_id)): Path<(String, String)>) -> ApiResult {
    let ws = worker(wall)?;
    let detail = ws
        .app
        .goal_detail(&ws.workspace_id, &goal_id, (&ws.caller.user_id, ws.role))
        .await?;
    Ok(json_response(&detail))
}

/// Change a goal
///
/// Changes what is sent; `null` clears a day or the parent. `archived: true` archives
/// the goal and `false` brings it back, if the workspace has room. Changing
/// `ownerUserId` takes the current owner, the maker or an administrator of the
/// workspace (unless the current owner is no longer an active member).
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/goals/{goalId}",
    operation_id = "patchGoal",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId),
    request_body = PatchGoal,
    responses((status = 200, description = "The goal as it is now.", body = GoalView)),
)]
async fn handle_patch_goal(
    wall: InLinked,
    Path((_, goal_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = worker(wall)?;
    let change = decode_object::<PatchGoal>(&body)?.check_request()?;
    let goal = ws
        .app
        .patch_goal(
            &ws.workspace_id,
            &goal_id,
            (&ws.caller.user_id, ws.role),
            &change,
        )
        .await?;
    Ok(json_response(&goal))
}

/// Remove a goal
///
/// Removes the goal with its key results and check-ins; the goals aligned under it stay,
/// at the top. Its owner, its maker or an administrator of the workspace removes it.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/goals/{goalId}",
    operation_id = "deleteGoal",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId),
    responses((status = 204, description = "The goal is removed.")),
)]
async fn handle_delete_goal(
    wall: InLinked,
    Path((_, goal_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = worker(wall)?;
    ws.app
        .delete_goal(&ws.workspace_id, &goal_id, (&ws.caller.user_id, ws.role))
        .await?;
    Ok(no_content())
}

/// Add a key result to a goal
///
/// Adds a key result counted by hand (`manual`), or read live from a board's cards done
/// (`board_cards_done`) or their share done (`board_cards_percent`), or from the goal
/// owner's hours (`time_hours`). A board is one of the workspace that the caller reads.
/// A goal has 20 key results at most.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/goals/{goalId}/key-results",
    operation_id = "createGoalKeyResult",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId),
    request_body = CreateKeyResult,
    responses((status = 201, description = "The key result added.", body = KeyResultView)),
)]
async fn handle_create_key_result(
    wall: InLinked,
    Path((_, goal_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = worker(wall)?;
    let new = decode_object::<CreateKeyResult>(&body)?.check_request()?;
    let kr = ws
        .app
        .create_key_result(
            &ws.workspace_id,
            &goal_id,
            (&ws.caller.user_id, ws.role),
            &new,
        )
        .await?;
    Ok(created(&kr))
}

/// Change a key result
///
/// Changes what is sent; a board it comes to read is one the caller reads.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/goals/{goalId}/key-results/{keyResultId}",
    operation_id = "patchGoalKeyResult",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId, GoalKeyResultId),
    request_body = PatchKeyResult,
    responses((status = 200, description = "The key result as it is now.", body = KeyResultView)),
)]
async fn handle_patch_key_result(
    wall: InLinked,
    Path((_, goal_id, key_result_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = worker(wall)?;
    let change = decode_object::<PatchKeyResult>(&body)?.check_request()?;
    let ids = (goal_id.as_str(), key_result_id.as_str());
    let kr = ws
        .app
        .patch_key_result(
            &ws.workspace_id,
            ids,
            (&ws.caller.user_id, ws.role),
            &change,
        )
        .await?;
    Ok(json_response(&kr))
}

/// Remove a key result
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/goals/{goalId}/key-results/{keyResultId}",
    operation_id = "deleteGoalKeyResult",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId, GoalKeyResultId),
    responses((status = 204, description = "The key result is removed.")),
)]
async fn handle_delete_key_result(
    wall: InLinked,
    Path((_, goal_id, key_result_id)): Path<(String, String, String)>,
) -> ApiResult {
    let ws = worker(wall)?;
    ws.app
        .delete_key_result(&ws.workspace_id, &goal_id, &key_result_id)
        .await?;
    Ok(no_content())
}

/// List the check-ins of a goal
///
/// Returns a page of the goal's check-ins, newest first, and the cursor of the next.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/goals/{goalId}/checkins",
    operation_id = "listGoalCheckins",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId, GoalCheckinCursor, GoalCheckinLimit),
    responses((status = 200, description = "A page of check-ins.", body = GoalCheckinPage)),
)]
async fn handle_list_checkins(
    wall: InLinked,
    Path((_, goal_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<CheckinsQuery>,
) -> ApiResult {
    let ws = worker(wall)?;
    let cursor = match query.cursor.as_str() {
        "" => None,
        text => Some(text.parse::<CheckinCursor>().map_err(|_| {
            AppError::bad_request("cursor is the nextCursor of a page").with_parameter("cursor")
        })?),
    };
    let limit = match query.limit.as_str() {
        "" => CHECKIN_PAGE_DEFAULT,
        text => text
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=CHECKIN_PAGE_MAX).contains(limit))
            .ok_or_else(|| {
                AppError::bad_request("limit is from 1 to 50").with_parameter("limit")
            })?,
    };
    let page = ws
        .app
        .goal_checkins(&ws.workspace_id, &goal_id, cursor.as_ref(), limit)
        .await?;
    Ok(json_response(&page))
}

/// Check in on a goal
///
/// Posts the week's check-in: its light (`on_track`, `at_risk`, `off_track`,
/// `achieved`), which becomes the goal's status, and three lines. Its progress is the
/// goal's from its key results as the caller reads them, synced as they post; without
/// key results, `progressPercent` or the last check-in's.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/goals/{goalId}/checkins",
    operation_id = "createGoalCheckin",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId),
    request_body = CreateGoalCheckin,
    responses((status = 201, description = "The check-in and the goal after it.", body = PostedGoalCheckin)),
)]
async fn handle_create_checkin(
    wall: InLinked,
    Path((_, goal_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = worker(wall)?;
    let new = decode_object::<CreateGoalCheckin>(&body)?.check_request()?;
    let posted = ws
        .app
        .post_goal_checkin(
            &ws.workspace_id,
            &goal_id,
            (&ws.caller.user_id, ws.role),
            &new,
        )
        .await?;
    Ok(created(&posted))
}

/// Remove a check-in
///
/// Its author or an administrator of the workspace removes it; the goal keeps its status.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/goals/{goalId}/checkins/{checkinId}",
    operation_id = "deleteGoalCheckin",
    tag = tag::GOALS,
    params(MemberWorkspaceId, GoalId, GoalCheckinId),
    responses((status = 204, description = "The check-in is removed.")),
)]
async fn handle_delete_checkin(
    wall: InLinked,
    Path((_, goal_id, checkin_id)): Path<(String, String, String)>,
) -> ApiResult {
    let ws = worker(wall)?;
    let ids = (goal_id.as_str(), checkin_id.as_str());
    ws.app
        .delete_goal_checkin(&ws.workspace_id, ids, (&ws.caller.user_id, ws.role))
        .await?;
    Ok(no_content())
}
