//! The knowledge graph of a workspace: what is in it the user reads, and what links it.

use fvoci_model::{
    GRAPH_DEFAULT_LIMIT, GRAPH_MAX_LIMIT, GraphDepth, GraphKinds, OrgKind, WorkspaceGraph, is_id,
};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    GraphCenter, GraphDepthParam, GraphFocusId, GraphKindsFilter, GraphLimit, MemberWorkspaceId,
};
use super::contract::tag;
use super::query::QueryParams;
use super::workspace::InLinked;
use super::{ApiResult, Delegated, Read, json_response};
use crate::app::{App, GraphAsked, GraphFocus};
use crate::error::AppError;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct GraphQuery {
    kinds: String,
    container_id: String,
    focus_id: String,
    depth: String,
    limit: String,
}

impl GraphQuery {
    /// What the query asks for, or 400 for a kind or a limit that is none.
    fn asked(mut self) -> Result<GraphAsked, AppError> {
        let kinds: GraphKinds = self.kinds.parse().map_err(|error| {
            AppError::bad_request(format_args!("{error}")).with_pointer("/kinds")
        })?;
        let limit = if self.limit.is_empty() {
            GRAPH_DEFAULT_LIMIT
        } else {
            self.limit
                .parse::<usize>()
                .ok()
                .filter(|limit| (1..=GRAPH_MAX_LIMIT).contains(limit))
                .ok_or_else(|| {
                    AppError::bad_request(format_args!(
                        "limit is a whole number from 1 to {GRAPH_MAX_LIMIT}"
                    ))
                    .with_pointer("/limit")
                })?
        };
        let focus = self.focus()?;
        let center = (!self.container_id.is_empty()).then_some(self.container_id);
        Ok(GraphAsked {
            kinds,
            center,
            focus,
            limit,
        })
    }

    /// The block a local graph is asked around, and how far it reaches: one link away
    /// unless `depth` says two. 400 for a depth other than 1 or 2, for a depth without a
    /// focus, and for a focus beside a center: each is told by the query alone.
    fn focus(&mut self) -> Result<Option<GraphFocus>, AppError> {
        if self.focus_id.is_empty() {
            if !self.depth.is_empty() {
                return Err(AppError::bad_request("depth is asked with focusId alone")
                    .with_pointer("/depth"));
            }
            return Ok(None);
        }
        if !self.container_id.is_empty() {
            return Err(
                AppError::bad_request("a graph has focusId or containerId, not both")
                    .with_pointer("/focusId"),
            );
        }
        let depth = if self.depth.is_empty() {
            GraphDepth::default()
        } else {
            self.depth.parse::<GraphDepth>().map_err(|error| {
                AppError::bad_request(format_args!("{error}")).with_pointer("/depth")
            })?
        };
        Ok(Some(GraphFocus {
            id: std::mem::take(&mut self.focus_id),
            depth,
        }))
    }
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_get_workspace_graph))
}

/// The knowledge graph of a workspace
///
/// The boards, wikis and courses of this workspace the user reads (as `getCard`,
/// `getPage` and `getUnit` ask), the cards, pages and units on them, and the edges
/// between those: what the body of one, or of a comment on it, names (`body_link`, to a
/// card, a page or a unit by a reference, or to a board by a board view of one of its
/// views), and what a card relation of a card names (`card_relation`, with its
/// `relationKind`). A diary and its entries are never in it, nor a template, a card that
/// is a template of its board's cards, or anything in the trash; an edge is told only
/// between two nodes of the answer. The workspace of the user's own space has no graph
/// (404, as a workspace the user is no member of).
///
/// At most `limit` nodes: the cards, pages and units the most linked first, then those
/// changed last, each with its container, then the other containers. `truncated` says
/// whether there was more to show than that, of what the user reads: a graph of one
/// container (`containerId`) or of fewer kinds (`kinds`) shows more of it.
///
/// A local graph (`focusId`) is the card, page or unit it is around and what is one link
/// away from it, or two (`depth`): what a body names or is named by, and what a card
/// relation names, of the same nodes and edges and under the same rules; a board a body
/// shows a view of is a node the graph goes no further from. At most 120 nodes (and no
/// more than `limit`), the most linked first at each step; `truncated` says whether a
/// step had more.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/graph",
    operation_id = "getWorkspaceGraph",
    tag = tag::REFERENCES,
    params(
        MemberWorkspaceId,
        GraphKindsFilter,
        GraphCenter,
        GraphFocusId,
        GraphDepthParam,
        GraphLimit
    ),
    responses((status = 200, description = "The graph.", body = WorkspaceGraph)),
)]
async fn handle_get_workspace_graph(
    Delegated(InLinked(ws), ..): Delegated<Read, InLinked>,
    QueryParams(query): QueryParams<GraphQuery>,
) -> ApiResult {
    if ws.kind == OrgKind::Personal {
        return Err(AppError::not_found("workspace"));
    }
    let asked = query.asked()?;
    let missing = if asked.focus.is_some() {
        "block"
    } else {
        "container"
    };
    // What has not the form of an identifier names nothing, and is answered so.
    let named = asked
        .focus
        .as_ref()
        .map(|focus| focus.id.as_str())
        .or(asked.center.as_deref());
    let graph = match named {
        Some(id) if !is_id(id) => None,
        _ => {
            ws.app
                .workspace_graph(&ws.caller.user_id, &ws.workspace_id, &asked)
                .await?
        }
    };
    let graph = graph.ok_or_else(|| AppError::not_found(missing))?;
    Ok(json_response(&graph))
}
