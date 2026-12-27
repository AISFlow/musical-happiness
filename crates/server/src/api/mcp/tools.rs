//! The tools of the MCP server: which there are ([`registry`]), what an agent is told of
//! them ([`catalog`]), workspace entry, and tool dispatch.
//!
//! A tool enters its workspace as a route under `/w/{workspaceId}` does ([`enter`]),
//! and does there what the route does, through the same functions: what a token may
//! read, write and reach is asked of it in one place, whichever way it came.

mod catalog;
mod entry;
mod planning;
mod records;
mod registry;

use std::sync::OnceLock;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

pub(super) use self::catalog::listed_for;
use self::entry::ENTERED_SHARED_ORG;
pub(super) use self::entry::{enter, enter_trips, enter_with_trips};
pub(super) use self::registry::{TOOLS, Tool};
use super::arguments::NoArguments;
pub(super) use super::rpc::McpPayload;
use super::rpc::{INTERNAL_ERROR, RpcError, RpcParams};
use super::{
    automations, boards, bookings, calendar, catalog as collections, fsrs, goals, journals,
    knowledge, papers, reader, reads, reviews, routines, study, time, time_summary, trips, writes,
};
use crate::app::{App, Caller};
use crate::error::{AppError, ErrorKind};

/// What stops a tool short of its result.
#[derive(Debug)]
pub(super) enum ToolError {
    /// The arguments are not what the tool takes.
    Arguments(String),
    /// The application refused, or failed.
    App(AppError),
    /// The application refused, or failed, after the tool wrote something.
    Partly(Box<Partly>),
}

/// What a tool wrote before a later step refused or failed.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct WrittenItem {
    /// Identifier of the item written.
    pub(super) id: String,
    /// Whether it was `"made"` or `"changed"`.
    pub(super) was: &'static str,
}

/// A refusal, or a failure, after a tool wrote something.
#[derive(Debug)]
pub(super) struct Partly {
    /// What refused, or failed.
    pub(super) error: AppError,
    /// What was written: its identifier and whether it was made or changed, told of
    /// with the problem.
    pub(super) written: WrittenItem,
}

impl From<AppError> for ToolError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl ToolError {
    /// Arguments that are not what the tool takes, for `why`.
    pub(super) fn arguments(why: &str) -> Self {
        Self::Arguments(why.to_owned())
    }
}

/// How a call of `tools/call` is answered when not with a result.
#[derive(Debug)]
pub(super) enum Failure {
    /// An error of the protocol.
    Rpc(RpcError),
    /// An answer of HTTP: a token that sent too many requests.
    Http(AppError),
}

/// Calls the tool `tools/call` names with `params`, for `caller`.
///
/// What the server refuses (a request it cannot do, what is not there or not the
/// caller's to do) is the tool's result, marked `isError`, with the problem as the
/// HTTP routes answer it. Arguments that are not what the tool takes and a tool that
/// is not there are errors of the protocol (`-32602`), a failure of the server is
/// `-32603`, and too many requests are answered as HTTP answers them (429).
///
/// # Errors
///
/// Returns the failure to answer with.
pub(super) async fn call(
    app: &App,
    caller: &Caller,
    RpcParams(mut params): RpcParams,
) -> Result<McpPayload, Failure> {
    let Some(Value::String(name)) = params.remove("name") else {
        return Err(Failure::Rpc(RpcError::invalid_params(
            "tools/call names the tool (name)",
        )));
    };
    let arguments = match params.remove("arguments") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(arguments @ Value::Object(_)) => arguments,
        Some(_) => {
            return Err(Failure::Rpc(RpcError::invalid_params(
                "the arguments are an object",
            )));
        }
    };
    let Some(tool) = Tool::named(&name) else {
        return Err(Failure::Rpc(RpcError::invalid_params(format!(
            "there is no tool {name}"
        ))));
    };
    // The tools a token does not cover are not listed to it; one called all the same is
    // refused here, before its arguments are read, and again where it enters its
    // workspace ([`enter`]).
    let (outcome, entered_shared_org) = ENTERED_SHARED_ORG
        .scope(OnceLock::new(), async {
            let outcome = match caller.require_scope(tool.scope()) {
                Ok(()) => run(tool, app, caller, arguments).await,
                Err(refused) => Err(ToolError::App(refused)),
            };
            let shared_org = ENTERED_SHARED_ORG.with(|slot| slot.get().cloned());
            (outcome, shared_org)
        })
        .await;
    match outcome {
        Ok(value) => {
            if let Some(org_app) = entered_shared_org {
                org_app.record_mcp_daily_activity().await;
            }
            Ok(McpPayload(answered(&value.0)))
        }
        Err(ToolError::Arguments(why)) => Err(Failure::Rpc(RpcError::invalid_params(format!(
            "{name}: {why}"
        )))),
        Err(ToolError::App(error)) => refused(error).map(McpPayload),
        Err(ToolError::Partly(partly)) => {
            Ok(McpPayload(refused_after(&partly.error, &partly.written)))
        }
    }
}

/// What a tool answers for an error of the application after it wrote `written`: the
/// problem with what was written (`written`), marked `isError`, whatever the error,
/// for the agent to change what is there rather than make it again. A failure of the
/// server is the server's problem, its reason in its log.
fn refused_after(error: &AppError, written: &WrittenItem) -> Value {
    error.log();
    let mut problem = serde_json::to_value(error.body()).expect("a problem is JSON");
    if let Value::Object(members) = &mut problem {
        members.insert(
            "written".to_owned(),
            serde_json::to_value(written).expect("written item is JSON"),
        );
    }
    refused_with(&problem)
}

/// What a tool answers for an error of the application.
fn refused(error: AppError) -> Result<Value, Failure> {
    match error.kind() {
        ErrorKind::RateLimited => Err(Failure::Http(error)),
        ErrorKind::Internal => {
            error.log();
            Err(Failure::Rpc(RpcError::new(
                INTERNAL_ERROR,
                "the server failed; the failure is in its log",
            )))
        }
        _ => {
            error.log();
            let problem = serde_json::to_value(error.body()).expect("a problem is JSON");
            Ok(refused_with(&problem))
        }
    }
}

/// The result of a tool that did what it was called for: `value` as the one text it
/// answers with.
fn answered(value: &Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "isError": false,
    })
}

/// The result of a tool that was refused: the problem, as the one text it answers with.
fn refused_with(problem: &Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": problem.to_string() }],
        "isError": true,
    })
}

/// Runs `tool` with `arguments`, read into what it takes.
async fn run(
    tool: Tool,
    app: &App,
    caller: &Caller,
    arguments: Value,
) -> Result<McpPayload, ToolError> {
    macro_rules! with_arguments {
        ($handler:path) => {
            $handler(app, caller, decode(arguments)?).await
        };
    }
    match tool {
        Tool::ListWorkspaces => {
            let NoArguments {} = decode(arguments)?;
            reads::list_workspaces(app, caller).await
        }
        Tool::GetWorkspaceOverview => with_arguments!(reads::overview),
        Tool::FindPeople => with_arguments!(reads::find_people),
        Tool::SearchWorkspace => with_arguments!(reads::search),
        Tool::ListCards => with_arguments!(reads::list_cards),
        Tool::GetItem => with_arguments!(reads::get_item),
        Tool::GetOutline => with_arguments!(reads::get_outline),
        Tool::ListComments => with_arguments!(reads::list_comments),
        Tool::ListActivity => with_arguments!(reads::list_activity),
        Tool::ListFiles => with_arguments!(reads::list_files),
        Tool::GetFileText => with_arguments!(reads::get_file_text),
        Tool::GetToday => with_arguments!(reads::today),
        Tool::ListTimeEntries => with_arguments!(time::list_time_entries),
        Tool::ListUnitReviews => with_arguments!(reviews::list_unit_reviews),
        Tool::ListDueReviewCards => with_arguments!(fsrs::list_due_review_cards),
        Tool::GetStudyUnitLinks => with_arguments!(fsrs::get_study_unit_links),
        Tool::ListAutomations => with_arguments!(automations::list_automations),
        Tool::PaperSearch => with_arguments!(papers::paper_search),
        Tool::PaperReadPages => with_arguments!(papers::paper_read_pages),
        Tool::PaperSimilar => with_arguments!(papers::paper_similar),
        Tool::PaperResolveCitations => with_arguments!(papers::paper_resolve_citations),
        Tool::PaperExportBibliography => with_arguments!(papers::paper_export_bibliography),
        Tool::ListJournals => with_arguments!(journals::list_journals),
        Tool::ListJournalEntries => with_arguments!(journals::list_journal_entries),
        Tool::GetJournalEntry => with_arguments!(journals::get_journal_entry),
        Tool::SaveCard => with_arguments!(writes::save_card),
        Tool::SaveCards => with_arguments!(writes::save_cards),
        Tool::SavePageOrUnit => with_arguments!(writes::save_page_or_unit),
        Tool::PostComment => with_arguments!(writes::post_comment),
        Tool::SaveTimeEntry => with_arguments!(time::save_time_entry),
        Tool::DeleteTimeEntry => with_arguments!(time::delete_time_entry),
        Tool::RecordUnitReview => with_arguments!(reviews::record_unit_review),
        Tool::CreateReviewCard => with_arguments!(fsrs::create_review_card),
        Tool::SetAutomationEnabled => with_arguments!(automations::set_automation_enabled),
        Tool::PaperIngestIdentifier => with_arguments!(papers::paper_ingest_identifier),
        Tool::CreateJournalEntry => with_arguments!(journals::create_journal_entry),
        Tool::UpdateJournalEntry => with_arguments!(journals::update_journal_entry),
        Tool::ListTrips => with_arguments!(trips::list_trips),
        Tool::GetTrip => with_arguments!(trips::get_trip),
        Tool::ListRoutines => with_arguments!(routines::list_routines),
        Tool::ListGoals => with_arguments!(goals::list_goals),
        Tool::ListReaderItems => with_arguments!(reader::list_reader_items),
        Tool::ListCatalogEntries => with_arguments!(collections::list_catalog_entries),
        Tool::SaveTripNote => with_arguments!(trips::save_trip_note),
        Tool::SaveTripExpense => with_arguments!(trips::save_trip_expense),
        Tool::LogRoutine => with_arguments!(routines::log_routine),
        Tool::RecordGoalCheckin => with_arguments!(goals::record_goal_checkin),
        Tool::ClipReaderUrl => with_arguments!(reader::clip_reader_url),
        Tool::SaveCatalogEntry => with_arguments!(collections::save_catalog_entry),
        Tool::GetBoardInsights => with_arguments!(boards::get_board_insights),
        Tool::ListMyWork => with_arguments!(boards::list_my_work),
        Tool::ListBoardViews => with_arguments!(boards::list_board_views),
        Tool::ListBoardForms => with_arguments!(bookings::list_board_forms),
        Tool::ListPageBacklinks => with_arguments!(knowledge::list_page_backlinks),
        Tool::ListUnlinkedMentions => with_arguments!(knowledge::list_unlinked_mentions),
        Tool::GetWorkspaceGraph => with_arguments!(knowledge::get_workspace_graph),
        Tool::ListPageRevisions => with_arguments!(knowledge::list_page_revisions),
        Tool::GetTimeSummary => with_arguments!(time_summary::get_time_summary),
        Tool::GetActiveTimer => with_arguments!(time_summary::get_active_timer),
        Tool::GetFsrsStats => with_arguments!(study::get_fsrs_stats),
        Tool::ListCalendarEvents => with_arguments!(calendar::list_calendar_events),
        Tool::ListBookingLinks => with_arguments!(bookings::list_booking_links),
        Tool::ListBookings => with_arguments!(bookings::list_bookings),
        Tool::ReviewFsrsCard => with_arguments!(study::review_fsrs_card),
        Tool::UpdateReviewCard => with_arguments!(study::update_review_card),
        Tool::SetBookingStatus => with_arguments!(bookings::set_booking_status),
    }
}

/// The arguments of a tool, read into what it takes.
fn decode<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolError> {
    serde_json::from_value(arguments).map_err(|error| ToolError::Arguments(error.to_string()))
}
