//! MCP tools for routines: the routines of a workspace with the caller's own days and
//! streaks, and one day of the caller's written.
//!
//! The days are the token owner's alone: of the others the caller is told what the
//! routines' screen tells them, how many took part.

use fvoci_model::routine::{PutRoutineLog, RoutineKind, RoutineView};
use fvoci_model::{ApiTokenScope, ContainerKinds, OrgKind};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller, Device, LogDateIn, RoutineReader, RoutinesListed};
use crate::error::AppError;

/// How many days of logs `list_routines` gives unless told, and at most.
const LOG_DAYS_GIVEN: u32 = 14;
const LOG_DAYS_GIVEN_MAX: u32 = 90;

/// Arguments for `list_routines`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListRoutinesArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// How many days of logs to give, up to today (1 to 90; 14 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 90)]
    days: Option<u32>,
    /// Whether archived routines are listed too.
    #[serde(default)]
    include_archived: bool,
}

/// Arguments for `log_routine`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct LogRoutineArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The routine (`list_routines`).
    routine_id: String,
    /// The day (`YYYY-MM-DD`): `today` of `list_routines`, or one of the 13 before it.
    date: String,
    /// How much was done: 1 for a `check`, up to 1,000,000 for a `metric`; 0 takes the
    /// day away, its note with it. Left out, a `check` is marked done.
    #[serde(default)]
    #[schema(minimum = 0.0, maximum = 1_000_000.0)]
    value: Option<f64>,
    /// A note of the day (at most 280 characters); the one it has stays if left out, and
    /// an empty one takes it away.
    #[serde(default)]
    #[schema(max_length = 280)]
    note: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedRoutines {
    today: String,
    week_start: String,
    logs_from: String,
    /// Whether a note of a day was cut to the 32 KiB of text one answer holds.
    logs_truncated: bool,
    shared: bool,
    routines: Vec<RoutineView>,
}

/// The workspace `workspace_id` for a member who works in it, whose routines may be
/// a team's or, in a user's own space, theirs alone.
async fn enter_worker(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
) -> Result<InWorkspace, AppError> {
    enter(app, caller, workspace_id, needs, ContainerKinds::BOARDS)
        .await?
        .require_no_guest()
}

fn reader(ws: &InWorkspace) -> RoutineReader<'_> {
    RoutineReader {
        workspace_id: &ws.workspace_id,
        user_id: &ws.caller.user_id,
        role: ws.role,
        kind: ws.kind,
    }
}

/// Lists the routines of the workspace with the caller's streaks and latest days.
pub(super) async fn list_routines(
    app: &App,
    caller: &Caller,
    arguments: ListRoutinesArguments,
) -> Result<McpPayload, ToolError> {
    let days = arguments.days.unwrap_or(LOG_DAYS_GIVEN);
    if !(1..=LOG_DAYS_GIVEN_MAX).contains(&days) {
        return Err(ToolError::arguments("days must be between 1 and 90"));
    }
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Read).await?;
    let listed = if arguments.include_archived {
        RoutinesListed::WithArchived
    } else {
        RoutinesListed::Active
    };
    let mut list = ws
        .app
        .latest_routines(&reader(&ws), &Device::default(), days, listed)
        .await?;
    let logs_truncated = cut_notes(&mut list.routines);
    Ok(to_json(&ListedRoutines {
        today: list.today,
        week_start: list.week_start,
        logs_from: list.from,
        logs_truncated,
        shared: ws.kind == OrgKind::Shared,
        routines: list.routines,
    })?)
}

/// Cuts the notes of the days of `routines` to the text one answer holds, today's first
/// and then the latest of each routine; whether any was cut.
fn cut_notes(routines: &mut [RoutineView]) -> bool {
    let mut budget = TextBudget::new();
    let mut cut = false;
    for today in routines
        .iter_mut()
        .filter_map(|routine| routine.today_log.as_mut())
    {
        cut |= budget.cut(&mut today.note);
    }
    for log in routines
        .iter_mut()
        .flat_map(|routine| routine.logs.iter_mut().rev())
    {
        cut |= budget.cut(&mut log.note);
    }
    cut
}

/// Writes one day of the caller's for a routine, or takes it away.
pub(super) async fn log_routine(
    app: &App,
    caller: &Caller,
    arguments: LogRoutineArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let value = match arguments.value {
        Some(value) => value,
        None => done_once(&ws, &arguments.routine_id).await?,
    };
    let request = PutRoutineLog {
        value,
        note: arguments.note,
    };
    let view = ws
        .app
        .put_routine_day(
            &reader(&ws),
            &Device::default(),
            (&arguments.routine_id, &arguments.date, LogDateIn::Arguments),
            Some(&request),
        )
        .await?;
    Ok(to_json(&view)?)
}

/// The value that marks the routine done where the caller gave none: 1 for a check. A
/// metric has no such value, and is asked for it.
async fn done_once(ws: &InWorkspace, routine_id: &str) -> Result<f64, ToolError> {
    match ws.app.routine(&reader(ws), routine_id).await?.kind {
        RoutineKind::Check => Ok(1.0),
        RoutineKind::Metric => Err(ToolError::arguments(
            "value is needed: the routine is a metric",
        )),
    }
}
