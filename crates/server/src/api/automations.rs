//! The automations of a board, which its admins manage under
//! `/w/{workspaceId}/boards/{boardId}/automations`: rules that run on every write of a
//! card of the board, in the write's transaction, with the rights of the admin who last
//! saved them.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{
    Automation, AutomationDryRun, AutomationDryRunRequest, AutomationPatch, AutomationRun,
    AutomationSettings, OrgKind, RefusalReason, Refusals, TimeZone,
};
use serde::de::DeserializeOwned;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::bodies::NewAutomation;
use super::contract::params::{AutomationId, BoardId, MemberWorkspaceId};
use super::contract::tag;
use super::workspace::InWorkspace;
use super::{
    ApiResult, created, decode_object, decode_object_with, json_response, no_content,
    require_container_permission,
};
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Decodes the settings of a rule, or a patch of them, from `body`: a time zone the
/// server's time zone database does not know is refused as the other settings are, by
/// its member (`/timeZone`), not as a body that does not decode.
fn decode_rule<T: DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    let (decoded, unknown_zone) = decode_object_with(body, |members| {
        let unknown = members
            .get("timeZone")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|zone| zone.parse::<TimeZone>().is_err());
        if unknown {
            members.remove("timeZone");
        }
        unknown
    })?;
    if unknown_zone {
        let mut refused = Refusals::new();
        refused.refuse_at("/timeZone", RefusalReason::Invalid, "no time zone");
        return Err(refused.into());
    }
    Ok(decoded)
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_list_automations, handle_create_automation))
        .routes(routes!(handle_update_automation, handle_delete_automation))
        .routes(routes!(handle_enable_automation))
        .routes(routes!(handle_disable_automation))
        .routes(routes!(handle_automation_runs))
        .routes(routes!(handle_dry_run_automations))
}

/// The board of the path, for one who may manage its automations: its admins, in an
/// organization people share. A board of a user's own space, and a template, has no
/// automations: it is not there for these routes.
pub(super) async fn admin_of(ws: &InWorkspace, board_id: &str) -> Result<(), AppError> {
    if ws.kind == OrgKind::Personal {
        return Err(AppError::not_found("board"));
    }
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        board_id,
        ContainerPermission::Share,
        "access denied to the automations of the board",
    )
    .await?;
    if ws.app.container(board_id).await?.is_template {
        return Err(AppError::not_found("board"));
    }
    Ok(())
}

/// The automations of a board
///
/// The rules of the board, in the order they run (the oldest first), each with its
/// owner (`ownerId`), whose rights it runs with, and why it does not run while it is
/// on (`paused`). For the board's admins (403 for anybody else who sees it); a board of
/// the user's own space has none, and is not there (404).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/automations",
    operation_id = "listBoardAutomations",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId),
    responses((status = 200, description = "The rules.", body = Vec<Automation>)),
)]
async fn handle_list_automations(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    Ok(json_response(&ws.app.board_automations(&board_id).await?))
}

/// Make an automation of a board
///
/// Makes a rule: when its `trigger` happens to a card of the board, if every one of its
/// `conditions` holds of the card, it runs its `actions` in order, in the transaction
/// of the write. Each part is one of a closed set; a part that names a property, an
/// option or a value the board does not have is refused (400) at the member at fault.
/// A rule has at most 10 conditions and 10 actions; a board has at most 50 rules; the
/// rules run at most 25 actions on each card of a write. The admin who makes it owns it: it
/// runs with their rights, and pauses once they may no longer manage the board's
/// automations. What a rule writes is its own doing, never a person's, and fires no
/// rule. For the board's admins (403 for anybody else).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/automations",
    operation_id = "createBoardAutomation",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId),
    request_body = NewAutomation,
    responses((status = 201, description = "The rule.", body = Automation)),
)]
async fn handle_create_automation(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    let settings: AutomationSettings = decode_rule(&body)?;
    let rule = ws
        .app
        .create_board_automation(&board_id, &settings, &ws.caller.user_id)
        .await?;
    Ok(created(&rule))
}

/// Change an automation of a board
///
/// Changes what the patch sends of the rule's settings, as `createBoardAutomation`
/// takes them, and keeps the rest; the settings are checked against the board as it is
/// now. Who changes it owns it from then on, and a paused rule runs again; a patch that
/// only turns it off (`{"enabled": false}`) leaves its owner. For the board's admins; a
/// rule of another board is not there (404).
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/boards/{boardId}/automations/{automationId}",
    operation_id = "updateBoardAutomation",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId, AutomationId),
    request_body = AutomationPatch,
    responses((status = 200, description = "The rule as it is now.", body = Automation)),
)]
async fn handle_update_automation(
    ws: InWorkspace,
    Path((_, board_id, automation_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    let patch: AutomationPatch = decode_rule(&body)?;
    let rule = ws
        .app
        .update_board_automation(&board_id, &automation_id, patch, &ws.caller.user_id)
        .await?;
    Ok(json_response(&rule))
}

/// Delete an automation of a board
///
/// Deletes the rule and its log; what it did stays. For the board's admins; a rule of
/// another board is not there (404).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/boards/{boardId}/automations/{automationId}",
    operation_id = "deleteBoardAutomation",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId, AutomationId),
    responses((status = 204, description = "The rule is deleted.")),
)]
async fn handle_delete_automation(
    ws: InWorkspace,
    Path((_, board_id, automation_id)): Path<(String, String, String)>,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    ws.app
        .delete_board_automation(&board_id, &automation_id)
        .await?;
    Ok(no_content())
}

/// Turn an automation of a board on
///
/// Turns the rule on, checked against the board as it is now (400 where it no longer
/// fits): who turns it on owns it from then on, and a paused rule runs again. For the
/// board's admins; a rule of another board is not there (404).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/automations/{automationId}/enable",
    operation_id = "enableBoardAutomation",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId, AutomationId),
    responses((status = 200, description = "The rule as it is now.", body = Automation)),
)]
async fn handle_enable_automation(
    ws: InWorkspace,
    Path((_, board_id, automation_id)): Path<(String, String, String)>,
) -> ApiResult {
    let patch = AutomationPatch {
        enabled: Some(true),
        ..AutomationPatch::default()
    };
    patch_rule(ws, &board_id, &automation_id, patch).await
}

/// Turn an automation of a board off
///
/// Turns the rule off; its owner stays. For the board's admins; a rule of another board
/// is not there (404).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/automations/{automationId}/disable",
    operation_id = "disableBoardAutomation",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId, AutomationId),
    responses((status = 200, description = "The rule as it is now.", body = Automation)),
)]
async fn handle_disable_automation(
    ws: InWorkspace,
    Path((_, board_id, automation_id)): Path<(String, String, String)>,
) -> ApiResult {
    let patch = AutomationPatch {
        enabled: Some(false),
        ..AutomationPatch::default()
    };
    patch_rule(ws, &board_id, &automation_id, patch).await
}

/// Changes a rule as `patch` says, for the board's admins.
async fn patch_rule(
    ws: InWorkspace,
    board_id: &str,
    automation_id: &str,
    patch: AutomationPatch,
) -> ApiResult {
    admin_of(&ws, board_id).await?;
    let rule = ws
        .app
        .update_board_automation(board_id, automation_id, patch, &ws.caller.user_id)
        .await?;
    Ok(json_response(&rule))
}

/// The log of an automation of a board
///
/// The rule's last 100 runs, the newest first: the card each ran on, what it did
/// (`effects`), or why it did nothing (`outcome` `skipped` or `paused`, with `reason`).
/// For the board's admins; a rule of another board is not there (404).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/automations/{automationId}/runs",
    operation_id = "listBoardAutomationRuns",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId, AutomationId),
    responses((status = 200, description = "The runs.", body = Vec<AutomationRun>)),
)]
async fn handle_automation_runs(
    ws: InWorkspace,
    Path((_, board_id, automation_id)): Path<(String, String, String)>,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    let runs = ws
        .app
        .board_automation_runs(&board_id, &automation_id)
        .await?;
    Ok(json_response(&runs))
}

/// Try the automations of a board on a card
///
/// Says of every rule of the board, in the order they run, whether a write of the card
/// would run it and what it would do: with `properties`, a write that sets those
/// values; without, as if what fires each rule had happened. Nothing is written, and
/// nobody is told. For the board's admins; a card of another board is not there (404).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/automations/dry-run",
    operation_id = "dryRunBoardAutomations",
    tag = tag::AUTOMATIONS,
    params(MemberWorkspaceId, BoardId),
    request_body = AutomationDryRunRequest,
    responses((status = 200, description = "What each rule would do.", body = AutomationDryRun)),
)]
async fn handle_dry_run_automations(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    admin_of(&ws, &board_id).await?;
    let request: AutomationDryRunRequest = decode_object(&body)?;
    let answer = ws
        .app
        .dry_run_board_automations(&board_id, &request)
        .await?;
    Ok(json_response(&answer))
}
