//! Card and wiki page citation HTTP endpoints:
//! - `/w/{workspaceId}/cards/{cardId}/citations` (`POST` accepts session or `library_sync`
//!   `fvoci_dav_` Bearer token for the Wave 25C Zotero plugin)
//! - `/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/citations` (for wiki pages
//!   and board cards). Every other kind of container is not there for them.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::ContainerKinds;
use fvoci_model::paper::{CreateCitationRequest, PaperCitationView};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::auth::{LibrarySyncWorkspace, reader_of};
use crate::api::cards::card_reached;
use crate::api::contract::params::{BlockId, CardId, CitationId, ContainerId, MemberWorkspaceId};
use crate::api::contract::tag;
use crate::api::workspace::{InLinked, InWorkspace};
use crate::api::{
    ApiResult, created, decode_object, json_response, no_content, require_container_permission,
};
use crate::app::App;
use crate::permissions::ContainerPermission;

const READ_DENIED: &str = "you cannot read citations in this container";
const WRITE_DENIED: &str = "you cannot edit citations in this container";

/// The workspace reaching the containers whose blocks may cite: boards and wikis.
pub(super) fn citing(ws: InWorkspace) -> InWorkspace {
    ws.reaching(ContainerKinds::BOARDS.union(ContainerKinds::WIKIS))
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_card_citations,
            handle_create_card_citation
        ))
        .routes(routes!(handle_delete_card_citation))
        .routes(routes!(
            handle_list_block_citations,
            handle_create_block_citation
        ))
        .routes(routes!(handle_delete_block_citation))
}

/// List citations on a board card
///
/// Returns every citation attached to the card, oldest first. Card readers always see the
/// bibliographic snapshot, while private item/file links are redacted unless the caller
/// can open the backing paper.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/cards/{cardId}/citations",
    operation_id = "listCardCitations",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, CardId),
    responses((status = 200, description = "Citations attached to the card.", body = Vec<PaperCitationView>)),
)]
async fn handle_list_card_citations(
    InLinked(ws): InLinked,
    Path((_, card_id)): Path<(String, String)>,
) -> ApiResult {
    let (_, card) = card_reached(
        &ws.app,
        &ws.caller.user_id,
        &card_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let citations = ws
        .app
        .list_block_citations(reader_of(&ws), &card.container_id, &card.id)
        .await?;
    Ok(json_response(&citations))
}

/// Attach a paper citation to a board card
///
/// Accepts either a browser session or `Authorization: Bearer fvoci_dav_...` with the
/// `library_sync` scope (enforcing workspace membership and card write permission).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/cards/{cardId}/citations",
    operation_id = "createCardCitation",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, CardId),
    request_body = CreateCitationRequest,
    responses((status = 201, description = "Created citation.", body = PaperCitationView)),
)]
async fn handle_create_card_citation(
    auth: LibrarySyncWorkspace,
    Path((_, card_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let (_, card) = card_reached(
        &auth.app,
        &auth.user_id,
        &card_id,
        ContainerPermission::ManageCards,
        WRITE_DENIED,
    )
    .await?;
    let req: CreateCitationRequest = decode_object(&body)?;
    let citation = auth
        .app
        .create_block_citation(auth.reader(), &card.container_id, &card.id, &req)
        .await?;
    Ok(created(&citation))
}

/// Remove a citation from a board card
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/cards/{cardId}/citations/{citationId}",
    operation_id = "deleteCardCitation",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, CardId, CitationId),
    responses((status = 204, description = "Citation deleted.")),
)]
async fn handle_delete_card_citation(
    InLinked(ws): InLinked,
    Path((_, card_id, citation_id)): Path<(String, String, String)>,
) -> ApiResult {
    let (_, card) = card_reached(
        &ws.app,
        &ws.caller.user_id,
        &card_id,
        ContainerPermission::ManageCards,
        WRITE_DENIED,
    )
    .await?;
    ws.app
        .delete_block_citation(&card.container_id, &card.id, &citation_id)
        .await?;
    Ok(no_content())
}

/// List citations on a board card or wiki page
///
/// Returns every citation attached to the card or wiki page, oldest first. Readers always
/// see the bibliographic snapshot, while private item/file links are redacted unless the
/// caller can open the backing paper.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/citations",
    operation_id = "listBlockCitations",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ContainerId, BlockId),
    responses((status = 200, description = "Citations attached to the block.", body = Vec<PaperCitationView>)),
)]
async fn handle_list_block_citations(
    InLinked(ws): InLinked,
    Path((_, container_id, block_id)): Path<(String, String, String)>,
) -> ApiResult {
    let ws = citing(ws);
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &container_id,
        ContainerPermission::View,
        READ_DENIED,
    )
    .await?;
    let citations = ws
        .app
        .list_block_citations(reader_of(&ws), &container_id, &block_id)
        .await?;
    Ok(json_response(&citations))
}

/// Attach a paper citation to a board card or wiki page
///
/// Links a board card or wiki page (never a diary) to a library item or WebDAV file with
/// optional page number and bounded quote (`<= 2,000` chars).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/citations",
    operation_id = "createBlockCitation",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ContainerId, BlockId),
    request_body = CreateCitationRequest,
    responses((status = 201, description = "Created citation.", body = PaperCitationView)),
)]
async fn handle_create_block_citation(
    InLinked(ws): InLinked,
    Path((_, container_id, block_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let ws = citing(ws);
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &container_id,
        ContainerPermission::ManageCards,
        WRITE_DENIED,
    )
    .await?;
    let req: CreateCitationRequest = decode_object(&body)?;
    let citation = ws
        .app
        .create_block_citation(reader_of(&ws), &container_id, &block_id, &req)
        .await?;
    Ok(created(&citation))
}

/// Remove a citation from a board card or wiki page
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/containers/{containerId}/blocks/{blockId}/citations/{citationId}",
    operation_id = "deleteBlockCitation",
    tag = tag::LIBRARY,
    params(MemberWorkspaceId, ContainerId, BlockId, CitationId),
    responses((status = 204, description = "Citation deleted.")),
)]
async fn handle_delete_block_citation(
    InLinked(ws): InLinked,
    Path((_, container_id, block_id, citation_id)): Path<(String, String, String, String)>,
) -> ApiResult {
    let ws = citing(ws);
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &container_id,
        ContainerPermission::ManageCards,
        WRITE_DENIED,
    )
    .await?;
    ws.app
        .delete_block_citation(&container_id, &block_id, &citation_id)
        .await?;
    Ok(no_content())
}
