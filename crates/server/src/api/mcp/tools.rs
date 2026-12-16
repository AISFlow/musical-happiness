//! The tools of the MCP server: what each is called, the scope of the token it needs,
//! workspace entry, and tool dispatch.
//!
//! A tool enters its workspace as a route under `/w/{workspaceId}` does ([`enter`]),
//! and does there what the route does, through the same functions: what a token may
//! read, write and reach is asked of it in one place, whichever way it came.

mod catalog;

use std::sync::OnceLock;

use fvoci_model::{ApiTokenScope, ContainerKinds, OrgKind};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

pub(super) use self::catalog::listed_for;
use super::arguments::NoArguments;
pub(super) use super::rpc::McpPayload;
use super::rpc::{INTERNAL_ERROR, RpcError, RpcParams};
use super::{automations, fsrs, journals, papers, reads, reviews, time, writes};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::{AppError, ErrorKind};

tokio::task_local! {
    /// Captures the shared-organization [`App`] entered during an active MCP `tools/call`
    /// so daily MCP activity is recorded only after the tool call succeeds (`Ok`) and
    /// never for personal spaces or failed calls.
    static ENTERED_SHARED_ORG: OnceLock<App>;
}

/// A tool of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    ListWorkspaces,
    GetWorkspaceOverview,
    FindPeople,
    SearchWorkspace,
    ListCards,
    GetItem,
    GetOutline,
    ListComments,
    ListActivity,
    ListFiles,
    GetFileText,
    GetToday,
    ListTimeEntries,
    ListUnitReviews,
    ListDueReviewCards,
    GetStudyUnitLinks,
    ListAutomations,
    PaperSearch,
    PaperReadPages,
    PaperSimilar,
    ListJournals,
    ListJournalEntries,
    GetJournalEntry,
    SaveCard,
    SaveCards,
    SavePageOrUnit,
    PostComment,
    SaveTimeEntry,
    DeleteTimeEntry,
    RecordUnitReview,
    CreateReviewCard,
    SetAutomationEnabled,
    PaperIngestIdentifier,
    PaperResolveCitations,
    PaperExportBibliography,
    CreateJournalEntry,
    UpdateJournalEntry,
}

/// Every tool, in the order they are listed: those that read, then those that write.
pub(super) const TOOLS: [Tool; 37] = [
    Tool::ListWorkspaces,
    Tool::GetWorkspaceOverview,
    Tool::FindPeople,
    Tool::SearchWorkspace,
    Tool::ListCards,
    Tool::GetItem,
    Tool::GetOutline,
    Tool::ListComments,
    Tool::ListActivity,
    Tool::ListFiles,
    Tool::GetFileText,
    Tool::GetToday,
    Tool::ListTimeEntries,
    Tool::ListUnitReviews,
    Tool::ListDueReviewCards,
    Tool::GetStudyUnitLinks,
    Tool::ListAutomations,
    Tool::PaperSearch,
    Tool::PaperReadPages,
    Tool::PaperSimilar,
    Tool::PaperResolveCitations,
    Tool::PaperExportBibliography,
    Tool::ListJournals,
    Tool::ListJournalEntries,
    Tool::GetJournalEntry,
    Tool::SaveCard,
    Tool::SaveCards,
    Tool::SavePageOrUnit,
    Tool::PostComment,
    Tool::SaveTimeEntry,
    Tool::DeleteTimeEntry,
    Tool::RecordUnitReview,
    Tool::CreateReviewCard,
    Tool::SetAutomationEnabled,
    Tool::PaperIngestIdentifier,
    Tool::CreateJournalEntry,
    Tool::UpdateJournalEntry,
];

impl Tool {
    /// The tool called `name`.
    pub(super) fn named(name: &str) -> Option<Self> {
        TOOLS.into_iter().find(|tool| tool.name() == name)
    }

    /// What it is called.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ListWorkspaces => "list_workspaces",
            Self::GetWorkspaceOverview => "get_workspace_overview",
            Self::FindPeople => "find_people",
            Self::SearchWorkspace => "search_workspace",
            Self::ListCards => "list_cards",
            Self::GetItem => "get_item",
            Self::GetOutline => "get_outline",
            Self::ListComments => "list_comments",
            Self::ListActivity => "list_activity",
            Self::ListFiles => "list_files",
            Self::GetFileText => "get_file_text",
            Self::GetToday => "get_today",
            Self::ListTimeEntries => "list_time_entries",
            Self::ListUnitReviews => "list_unit_reviews",
            Self::ListDueReviewCards => "list_due_review_cards",
            Self::GetStudyUnitLinks => "get_study_unit_links",
            Self::ListAutomations => "list_automations",
            Self::PaperSearch => "paper_search",
            Self::PaperReadPages => "paper_read_pages",
            Self::PaperSimilar => "paper_similar",
            Self::ListJournals => "list_journals",
            Self::ListJournalEntries => "list_journal_entries",
            Self::GetJournalEntry => "get_journal_entry",
            Self::SaveCard => "save_card",
            Self::SaveCards => "save_cards",
            Self::SavePageOrUnit => "save_page_or_unit",
            Self::PostComment => "post_comment",
            Self::SaveTimeEntry => "save_time_entry",
            Self::DeleteTimeEntry => "delete_time_entry",
            Self::RecordUnitReview => "record_unit_review",
            Self::CreateReviewCard => "create_review_card",
            Self::SetAutomationEnabled => "set_automation_enabled",
            Self::PaperIngestIdentifier => "paper_ingest_identifier",
            Self::PaperResolveCitations => "paper_resolve_citations",
            Self::PaperExportBibliography => "paper_export_bibliography",
            Self::CreateJournalEntry => "create_journal_entry",
            Self::UpdateJournalEntry => "update_journal_entry",
        }
    }

    /// The scope of the token it needs.
    pub(super) fn scope(self) -> ApiTokenScope {
        match self {
            Self::SaveCard
            | Self::SaveCards
            | Self::SavePageOrUnit
            | Self::PostComment
            | Self::SaveTimeEntry
            | Self::DeleteTimeEntry
            | Self::RecordUnitReview
            | Self::CreateReviewCard
            | Self::SetAutomationEnabled
            | Self::PaperIngestIdentifier
            | Self::CreateJournalEntry
            | Self::UpdateJournalEntry => ApiTokenScope::Write,
            _ => ApiTokenScope::Read,
        }
    }
}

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

async fn run(
    tool: Tool,
    app: &App,
    caller: &Caller,
    arguments: Value,
) -> Result<McpPayload, ToolError> {
    match tool {
        Tool::ListWorkspaces => {
            let NoArguments {} = decode(arguments)?;
            reads::list_workspaces(app, caller).await
        }
        Tool::GetWorkspaceOverview => reads::overview(app, caller, decode(arguments)?).await,
        Tool::FindPeople => reads::find_people(app, caller, decode(arguments)?).await,
        Tool::SearchWorkspace => reads::search(app, caller, decode(arguments)?).await,
        Tool::ListCards => reads::list_cards(app, caller, decode(arguments)?).await,
        Tool::GetItem => reads::get_item(app, caller, decode(arguments)?).await,
        Tool::GetOutline => reads::get_outline(app, caller, decode(arguments)?).await,
        Tool::ListComments => reads::list_comments(app, caller, decode(arguments)?).await,
        Tool::ListActivity => reads::list_activity(app, caller, decode(arguments)?).await,
        Tool::ListFiles => reads::list_files(app, caller, decode(arguments)?).await,
        Tool::GetFileText => reads::get_file_text(app, caller, decode(arguments)?).await,
        Tool::GetToday => reads::today(app, caller, decode(arguments)?).await,
        Tool::ListTimeEntries => time::list_time_entries(app, caller, decode(arguments)?).await,
        Tool::ListUnitReviews => reviews::list_unit_reviews(app, caller, decode(arguments)?).await,
        Tool::ListDueReviewCards => {
            fsrs::list_due_review_cards(app, caller, decode(arguments)?).await
        }
        Tool::GetStudyUnitLinks => {
            fsrs::get_study_unit_links(app, caller, decode(arguments)?).await
        }
        Tool::ListAutomations => {
            automations::list_automations(app, caller, decode(arguments)?).await
        }
        Tool::PaperSearch => papers::paper_search(app, caller, decode(arguments)?).await,
        Tool::PaperReadPages => papers::paper_read_pages(app, caller, decode(arguments)?).await,
        Tool::PaperSimilar => papers::paper_similar(app, caller, decode(arguments)?).await,
        Tool::PaperResolveCitations => {
            papers::paper_resolve_citations(app, caller, decode(arguments)?).await
        }
        Tool::PaperExportBibliography => {
            papers::paper_export_bibliography(app, caller, decode(arguments)?).await
        }
        Tool::ListJournals => journals::list_journals(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::ListJournalEntries => journals::list_journal_entries(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::GetJournalEntry => journals::get_journal_entry(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::SaveCard => writes::save_card(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::SaveCards => writes::save_cards(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::SavePageOrUnit => writes::save_page_or_unit(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::PostComment => writes::post_comment(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::SaveTimeEntry => time::save_time_entry(app, caller, decode(arguments)?).await,
        Tool::DeleteTimeEntry => time::delete_time_entry(app, caller, decode(arguments)?).await,
        Tool::RecordUnitReview => {
            reviews::record_unit_review(app, caller, decode(arguments)?).await
        }
        Tool::CreateReviewCard => fsrs::create_review_card(app, caller, decode(arguments)?).await,
        Tool::SetAutomationEnabled => {
            automations::set_automation_enabled(app, caller, decode(arguments)?).await
        }
        Tool::PaperIngestIdentifier => {
            papers::paper_ingest_identifier(app, caller, decode(arguments)?).await
        }
        Tool::CreateJournalEntry => journals::create_journal_entry(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
        Tool::UpdateJournalEntry => journals::update_journal_entry(app, caller, decode(arguments)?)
            .await
            .map(McpPayload),
    }
}

/// The arguments of a tool, read into what it takes.
fn decode<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolError> {
    serde_json::from_value(arguments).map_err(|error| ToolError::Arguments(error.to_string()))
}

/// The workspace `workspace_id` for `caller`, as `Delegated<N, W>` enters it for a
/// request: refused to a token whose scope does not cover `needs`, then entered as any
/// route under `/w/{workspaceId}` enters it (who is let in, and what a token reaches
/// of it, asked of `App::enter_workspace_as`), reaching the containers of `kinds`,
/// never more than the caller may (a token no diary).
///
/// Records the shared-organization [`App`] on the active MCP call scope when the entered
/// workspace belongs to an [`OrgKind::Shared`] organization so [`call`] marks daily MCP
/// activity after the tool succeeds. Personal spaces are never recorded.
///
/// # Errors
///
/// Returns 403 with the reason `token_scope_insufficient`, 404 unless the caller is a
/// member of the workspace that a token reaches, and the errors of
/// `App::enter_workspace_as`.
pub(super) async fn enter(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
    kinds: ContainerKinds,
) -> Result<InWorkspace, AppError> {
    caller.require_scope(needs)?;
    let ws = InWorkspace::enter_as(app, caller.clone(), workspace_id.to_owned())
        .await?
        .reaching(kinds);
    if ws.kind == OrgKind::Shared
        && let Err(error) = ENTERED_SHARED_ORG.try_with(|slot| {
            slot.get_or_init(|| ws.app.clone());
        })
    {
        tracing::debug!(%error, "MCP workspace entered outside a tool call scope");
    }
    Ok(ws)
}
