//! The papers of the library likest one.

use fvoci_model::search::embedding::SimilarPapers;
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{optional_uuid, reader_of};
use crate::api::contract::params::{
    LibraryDavNodeIdQuery, LibraryItemKeyQuery, LibraryOwnerIdParam, MemberWorkspaceId,
    ZoteroLibraryIdParam,
};
use crate::api::contract::tag;
use crate::api::query::{QueryParams, non_empty_opt};
use crate::api::workspace::InLinked;
use crate::api::{ApiResult, json_response};
use crate::app::{App, LibraryItemLocator};

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_similar_library_papers))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct SimilarQuery {
    item_key: String,
    owner_id: String,
    library_id: String,
    dav_node_id: String,
}

/// Papers like one in the library
///
/// Up to five papers the caller reads in the workspace (their own, and those shared with
/// it), likest the paper `itemKey` or `davNodeId` names, each at its likest page: by the
/// vectors already made of their pages, so the asking sends nothing to a provider. Only
/// the vectors of the organization's active model are read; where it makes none, or its
/// model is being changed, `hits` is empty and `vectors` says why (`vectors_off`,
/// `indexing`). An item the caller does not read is 404; a file they do not read has
/// none like it. The asking is one of the caller's searches: their allowance (429,
/// `Retry-After`), one of the turns the vectors may hold of the server's searches of the
/// database, and three seconds; where it has none, or no answer by then, `hits` is empty
/// and `vectors` says why (`busy`, `timeout`).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/library/similar",
    operation_id = "listSimilarLibraryPapers",
    tag = tag::LIBRARY,
    params(
        MemberWorkspaceId,
        LibraryItemKeyQuery,
        LibraryOwnerIdParam,
        ZoteroLibraryIdParam,
        LibraryDavNodeIdQuery,
    ),
    responses((status = 200, description = "The papers likest it.", body = SimilarPapers)),
)]
async fn handle_similar_library_papers(
    InLinked(ws): InLinked,
    QueryParams(query): QueryParams<SimilarQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let item_key = non_empty_opt(&query.item_key);
    let owner_id = optional_uuid(&query.owner_id, "ownerId")?;
    let library_id = non_empty_opt(&query.library_id);
    let dav_node_id = optional_uuid(&query.dav_node_id, "davNodeId")?;
    let locator = LibraryItemLocator {
        item_key: item_key.as_deref(),
        owner_id: owner_id.as_deref(),
        library_id: library_id.as_deref(),
        dav_node_id: dav_node_id.as_deref(),
    };
    let res = Box::pin(ws.app.similar_papers(reader_of(&ws), locator)).await?;
    Ok(json_response(&res))
}
