//! MCP tools for how the notes of a workspace hang together: `list_page_backlinks`,
//! `list_unlinked_mentions`, `get_workspace_graph` and `list_page_revisions`.
//!
//! They ask what `getReferencesTo`, `getUnlinkedMentions`, `getWorkspaceGraph` and
//! `getPageBodyVersions` ask, of the same functions: nothing of a diary is linked, mentioned,
//! drawn or kept there, and what the caller does not read is left out without a word.

use fvoci_model::knowledge::UnlinkedMention;
use fvoci_model::{
    ApiTokenScope, BodyVersion, ContainerKinds, GRAPH_MAX_LIMIT, GraphDepth, GraphKinds,
    GraphNodeKind, LinkedBlock, OrgKind, is_id,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::{from_one, text, to_json};
use super::tools::{McpPayload, ToolError, enter};
use crate::api::query::PagingQuery;
use crate::api::wikis::{READ_DENIED, page_with_permission};
use crate::app::{App, Caller, GraphAsked, GraphFocus};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// The most a page of `list_page_backlinks` holds.
const BACKLINKS_GIVEN_MAX: u32 = 200;
/// How many nodes `get_workspace_graph` gives unless told.
const GRAPH_NODES_GIVEN: usize = 100;
/// The most kinds of node it is asked for: as many as there are.
const GRAPH_KINDS_MAX: usize = 8;
/// How many revisions `list_page_revisions` gives unless told, and at most.
const REVISIONS_GIVEN: u32 = 20;
const REVISIONS_GIVEN_MAX: u32 = 100;

/// Arguments for `list_page_backlinks`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListPageBacklinksArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The page, card or unit that is linked to.
    item_id: String,
    /// The page of the list, from 1.
    #[serde(default)]
    #[schema(minimum = 1)]
    page: Option<u32>,
    /// How many a page of the list holds (1 to 200; 50 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 200)]
    per_page: Option<u32>,
}

/// Arguments for `list_unlinked_mentions`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListUnlinkedMentionsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The page, card or unit whose title or other names are looked for.
    item_id: String,
}

/// Arguments for `get_workspace_graph`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetWorkspaceGraphArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Only the nodes of these kinds; every kind if left out.
    #[serde(default)]
    #[schema(inline, max_items = 8)]
    kinds: Option<Vec<GraphNodeKind>>,
    /// Only what is on this board, wiki, course or journal. Not with `focusId`.
    #[serde(default)]
    container_id: Option<String>,
    /// Only what is linked to this card, page or unit.
    #[serde(default)]
    focus_id: Option<String>,
    /// How many links away from `focusId` to go (1 or 2; 1 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 2)]
    depth: Option<u8>,
    /// How many nodes to give (1 to 500; 100 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 500)]
    limit: Option<usize>,
}

/// Arguments for `list_page_revisions`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListPageRevisionsArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The wiki.
    wiki_id: String,
    /// The page.
    page_id: String,
    /// How many revisions to give, the newest first (1 to 100; 20 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize)]
struct Backlinks {
    backlinks: Vec<LinkedBlock>,
}

#[derive(Debug, Serialize)]
struct Mentions {
    mentions: Vec<UnlinkedMention>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PageRevisions {
    page_id: String,
    title: String,
    revisions: Vec<BodyVersion>,
    /// How many are kept.
    total: usize,
}

/// Lists what links to a page, card or unit.
pub(super) async fn list_page_backlinks(
    app: &App,
    caller: &Caller,
    arguments: ListPageBacklinksArguments,
) -> Result<McpPayload, ToolError> {
    let per_page = arguments.per_page;
    if per_page.is_some_and(|asked| !(1..=BACKLINKS_GIVEN_MAX).contains(&asked)) {
        return Err(ToolError::arguments("perPage must be between 1 and 200"));
    }
    let page = PagingQuery {
        page: text(from_one(arguments.page)?),
        per_page: text(per_page),
    }
    .into_list_page()?;
    let item_id = item_named(&arguments.item_id)?;
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let backlinks = ws
        .app
        .references_to(&ws.caller.user_id, &ws.workspace_id, item_id, page)
        .await?
        .ok_or_else(|| AppError::not_found("block"))?;
    Ok(to_json(&Backlinks { backlinks })?)
}

/// Lists the texts that name a page, card or unit without a link to it.
pub(super) async fn list_unlinked_mentions(
    app: &App,
    caller: &Caller,
    arguments: ListUnlinkedMentionsArguments,
) -> Result<McpPayload, ToolError> {
    let item_id = item_named(&arguments.item_id)?;
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let mentions = ws
        .app
        .unlinked_mentions(&ws.caller.user_id, &ws.workspace_id, item_id)
        .await?
        .ok_or_else(|| AppError::not_found("block"))?;
    Ok(to_json(&Mentions { mentions })?)
}

/// `id`, unless it has not the form of an identifier: it names nothing then, and is
/// answered so.
fn item_named(id: &str) -> Result<&str, AppError> {
    if is_id(id) {
        Ok(id)
    } else {
        Err(AppError::not_found("block"))
    }
}

/// Reads the graph of what links what in a workspace.
pub(super) async fn get_workspace_graph(
    app: &App,
    caller: &Caller,
    arguments: GetWorkspaceGraphArguments,
) -> Result<McpPayload, ToolError> {
    let (workspace_id, asked) = graph_asked(arguments)?;
    let ws = enter(
        app,
        caller,
        &workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    if ws.kind == OrgKind::Personal {
        return Err(AppError::not_found("workspace").into());
    }
    let (named, what) = match (&asked.focus, &asked.center) {
        (Some(focus), _) => (Some(&focus.id), "block"),
        (None, center) => (center.as_ref(), "container"),
    };
    if named.is_some_and(|id| !is_id(id)) {
        return Err(AppError::not_found(what).into());
    }
    let graph = ws
        .app
        .workspace_graph(&ws.caller.user_id, &ws.workspace_id, &asked)
        .await?
        .ok_or_else(|| AppError::not_found(what))?;
    Ok(to_json(&graph)?)
}

/// The workspace, and what `arguments` ask of its graph.
fn graph_asked(arguments: GetWorkspaceGraphArguments) -> Result<(String, GraphAsked), ToolError> {
    let limit = arguments.limit.unwrap_or(GRAPH_NODES_GIVEN);
    if !(1..=GRAPH_MAX_LIMIT).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 500"));
    }
    let depth = match arguments.depth {
        None | Some(1) => GraphDepth::One,
        Some(2) => GraphDepth::Two,
        Some(_) => return Err(ToolError::arguments("depth is 1 or 2")),
    };
    if arguments.depth.is_some() && arguments.focus_id.is_none() {
        return Err(ToolError::arguments("depth is asked with focusId alone"));
    }
    if arguments.focus_id.is_some() && arguments.container_id.is_some() {
        return Err(ToolError::arguments(
            "a graph has focusId or containerId, not both",
        ));
    }
    if arguments
        .kinds
        .as_ref()
        .is_some_and(|kinds| kinds.len() > GRAPH_KINDS_MAX)
    {
        return Err(ToolError::arguments("kinds are at most 8"));
    }
    let kinds = arguments
        .kinds
        .filter(|kinds| !kinds.is_empty())
        .map_or(GraphKinds::ALL, GraphKinds::from_iter);
    let asked = GraphAsked {
        kinds,
        center: arguments.container_id,
        focus: arguments.focus_id.map(|id| GraphFocus { id, depth }),
        limit,
    };
    Ok((arguments.workspace_id, asked))
}

/// Lists the versions kept of a page's body, without their bodies.
pub(super) async fn list_page_revisions(
    app: &App,
    caller: &Caller,
    arguments: ListPageRevisionsArguments,
) -> Result<McpPayload, ToolError> {
    let limit = arguments.limit.unwrap_or(REVISIONS_GIVEN);
    if !(1..=REVISIONS_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 100"));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::WIKIS,
    )
    .await?;
    let page = page_with_permission(
        &ws,
        &arguments.wiki_id,
        &arguments.page_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let mut revisions = ws.app.body_versions(&page.id).await?;
    let total = revisions.len();
    revisions.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(to_json(&PageRevisions {
        page_id: page.id,
        title: page.title,
        revisions,
        total,
    })?)
}
