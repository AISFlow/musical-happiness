//! The tools of a board's automations (`list_automations`, `set_automation_enabled`):
//! what the routes under `/w/{workspaceId}/boards/{boardId}/automations` do, for the
//! board's admins, through the same functions.

use fvoci_model::{ApiTokenScope, Automation, AutomationPatch, ContainerKinds};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::automations::admin_of;
use crate::app::{App, Caller};

/// The automations of a board.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListAutomationsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The board.
    pub(super) board_id: String,
}

/// A rule of a board to turn on or off.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SetAutomationEnabledArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The board.
    pub(super) board_id: String,
    /// The rule, as `list_automations` names it.
    pub(super) automation_id: String,
    /// Whether it runs: `true` turns it on (checked against the board as it is now, and
    /// the caller owns it from then on), `false` off.
    pub(super) enabled: bool,
}

#[derive(Serialize)]
struct AutomationsAnswer<'a> {
    automations: &'a [Automation],
}

#[derive(Serialize)]
struct AutomationAnswer<'a> {
    automation: &'a Automation,
}

pub(super) async fn list_automations(
    app: &App,
    caller: &Caller,
    arguments: ListAutomationsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::BOARDS,
    )
    .await?;
    admin_of(&ws, &arguments.board_id).await?;
    let rules = ws.app.board_automations(&arguments.board_id).await?;
    Ok(to_json(&AutomationsAnswer {
        automations: &rules,
    })?)
}

pub(super) async fn set_automation_enabled(
    app: &App,
    caller: &Caller,
    arguments: SetAutomationEnabledArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::BOARDS,
    )
    .await?;
    admin_of(&ws, &arguments.board_id).await?;
    let patch = AutomationPatch {
        enabled: Some(arguments.enabled),
        ..AutomationPatch::default()
    };
    let rule = ws
        .app
        .update_board_automation(
            &arguments.board_id,
            &arguments.automation_id,
            patch,
            &ws.caller.user_id,
        )
        .await?;
    Ok(to_json(&AutomationAnswer { automation: &rule })?)
}
