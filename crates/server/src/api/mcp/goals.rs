//! MCP tools for goals (OKR): the objectives of a workspace with their key results and
//! latest check-in, and a check-in posted.
//!
//! A key result that is read from a board or from time entries is given live only where
//! the token reaches its source, as its last synced value otherwise, as the goals'
//! screen does for a person.

use fvoci_model::goal::{
    CheckinStatus, CreateGoalCheckin, GOAL_SEARCH_MAX_CHARS, GoalFilter, GoalStatus, GoalView,
    PatchKeyResult,
};
use fvoci_model::{ApiTokenScope, ContainerKinds};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::done::Done;
use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// The most words a search of the goals' titles and descriptions has.
const SEARCH_WORDS_MAX: usize = 8;

/// Arguments for `list_goals`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListGoalsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Only the goals of this period (`periods` of the answer names them).
    #[serde(default)]
    period: Option<String>,
    /// Only the goals of this status.
    #[serde(default)]
    #[schema(inline)]
    status: Option<GoalStatus>,
    /// Only the goals whose title or description holds every word of it (at most 8
    /// words, 200 characters).
    #[serde(default)]
    #[schema(max_length = 200)]
    query: Option<String>,
    /// Whether archived goals are listed too.
    #[serde(default)]
    include_archived: bool,
}

/// Arguments for `record_goal_checkin`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RecordGoalCheckinArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The goal (`list_goals`).
    goal_id: String,
    // Described by its type: a field's own description would wrap the enum in an
    // `allOf` with an object, which no value is.
    #[schema(inline)]
    status: CheckinStatus,
    /// What moved since the last check-in (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    progress_note: String,
    /// What is in the way (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    blockers_note: String,
    /// What comes next (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    next_focus_note: String,
    /// The progress, 0 to 100, of a goal without key results; of one that has them, it
    /// is counted from theirs.
    #[serde(default)]
    #[schema(minimum = 0, maximum = 100)]
    progress_percent: Option<u8>,
    /// A key result of the goal to set first, sent with `currentValue`: a `manual` one,
    /// as the others are read from their source.
    #[serde(default)]
    key_result_id: Option<String>,
    /// The key result's value now.
    #[serde(default)]
    current_value: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedGoals {
    goals: Vec<GoalView>,
    periods: Vec<String>,
    active_count: u32,
    active_limit: u32,
    text_truncated: bool,
}

/// The workspace `workspace_id` for a member who works in it, reaching the containers a
/// key result may be read from.
async fn enter_worker(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
) -> Result<InWorkspace, AppError> {
    enter(app, caller, workspace_id, needs, ContainerKinds::LINKED)
        .await?
        .require_no_guest()
}

/// Cuts what the goals say to what one answer holds; whether anything was cut.
fn cut_texts(goals: &mut [GoalView]) -> bool {
    let mut budget = TextBudget::new();
    let mut truncated = false;
    for view in goals {
        truncated |= budget.cut(&mut view.goal.description);
        if let Some(checkin) = &mut view.latest_checkin {
            truncated |= budget.cut(&mut checkin.progress_note);
            truncated |= budget.cut(&mut checkin.blockers_note);
            truncated |= budget.cut(&mut checkin.next_focus_note);
        }
    }
    truncated
}

/// Lists the goals of the workspace with their key results and latest check-ins.
pub(super) async fn list_goals(
    app: &App,
    caller: &Caller,
    arguments: ListGoalsArguments,
) -> Result<McpPayload, ToolError> {
    let query = arguments.query.unwrap_or_default();
    if query.chars().count() > GOAL_SEARCH_MAX_CHARS {
        return Err(ToolError::arguments("query is at most 200 characters"));
    }
    let words: Vec<String> = query.split_whitespace().map(str::to_owned).collect();
    if words.len() > SEARCH_WORDS_MAX {
        return Err(ToolError::arguments("query has at most 8 words"));
    }
    let filter = GoalFilter {
        period: arguments.period.filter(|period| !period.is_empty()),
        status: arguments.status,
        include_archived: arguments.include_archived,
        words,
    };
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Read).await?;
    let mut list = ws
        .app
        .list_goals(&ws.workspace_id, (&ws.caller.user_id, ws.role), &filter)
        .await?;
    let text_truncated = cut_texts(&mut list.goals);
    Ok(to_json(&ListedGoals {
        goals: list.goals,
        periods: list.periods,
        active_count: list.active_count,
        active_limit: list.active_limit,
        text_truncated,
    })?)
}

/// Posts a check-in of a goal, after setting the value of a key result of it if asked:
/// the progress the check-in keeps counts it.
pub(super) async fn record_goal_checkin(
    app: &App,
    caller: &Caller,
    arguments: RecordGoalCheckinArguments,
) -> Result<McpPayload, ToolError> {
    let key_result = match (arguments.key_result_id, arguments.current_value) {
        (None, None) => None,
        (Some(id), Some(value)) => Some((id, value)),
        _ => {
            return Err(ToolError::arguments(
                "keyResultId and currentValue set a key result together: send both or none",
            ));
        }
    };
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let by = (ws.caller.user_id.as_str(), ws.role);
    let goal_id = arguments.goal_id.as_str();
    // Both are checked before either is written.
    let checkin = CreateGoalCheckin {
        status: arguments.status,
        progress_note: arguments.progress_note,
        blockers_note: arguments.blockers_note,
        next_focus_note: arguments.next_focus_note,
        progress_percent: arguments.progress_percent,
    }
    .check_request()
    .map_err(AppError::from)?;
    let mut done = Done::changing(goal_id);
    if let Some((key_result_id, value)) = &key_result {
        let change = PatchKeyResult {
            current_value: Some(*value),
            ..PatchKeyResult::default()
        }
        .check_request()
        .map_err(AppError::from)?;
        require_open(&ws, goal_id).await?;
        ws.app
            .patch_key_result(&ws.workspace_id, (goal_id, key_result_id), by, &change)
            .await?;
        done = Done::changing(key_result_id);
        done.wrote();
    }
    let posted = ws
        .app
        .post_goal_checkin(&ws.workspace_id, goal_id, by, &checkin)
        .await
        .map_err(|error| done.told(error))?;
    done.finish(to_json(&posted))
}

/// Refuses a goal that takes no check-in before a key result of it is set for one. What
/// changes of the goal after this is told of with what was written ([`Done`]).
async fn require_open(ws: &InWorkspace, goal_id: &str) -> Result<(), AppError> {
    let by = (ws.caller.user_id.as_str(), ws.role);
    let detail = ws.app.goal_detail(&ws.workspace_id, goal_id, by).await?;
    let goal = &detail.view.goal;
    if goal.archived_at.is_some() || goal.status == GoalStatus::Dropped {
        return Err(AppError::bad_request(
            "an archived or dropped goal takes no check-ins; take it up again first",
        ));
    }
    Ok(())
}
