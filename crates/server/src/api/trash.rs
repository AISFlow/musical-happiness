//! Lists and lifecycle actions for Trash: deleted cards, boards/wikis, WebDAV files,
//! restoring items, permanent deletion, and emptying workspace Trash.

use axum::extract::Path;
use fvoci_model::{DeletedDavItem, DeletedItem, EmptyTrashResult};
use serde::Deserialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{
    BoardId, ContainerId, DavNodeId, MemberWorkspaceId, Page, PerPage, TrashDavScope, WorkspaceId,
};
use super::contract::tag;
use super::query::{PagingQuery, QueryParams};
use super::workspace::{InContainer, InWorkspace};
use super::{ApiResult, json_response, no_content, require_container_permission};
use crate::app::{App, DavTrashScope};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_deleted_cards))
        .routes(routes!(handle_get_deleted_containers))
        .routes(routes!(handle_purge_deleted_container))
        .routes(routes!(handle_empty_workspace_trash))
        .routes(routes!(handle_get_deleted_dav_nodes))
        .routes(routes!(handle_restore_deleted_dav_node))
        .routes(routes!(handle_purge_deleted_dav_node))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct DavTrashListQuery {
    page: String,
    per_page: String,
    scope: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct DavTrashScopeQuery {
    scope: String,
}

fn parse_dav_trash_scope(raw: &str) -> Result<DavTrashScope, AppError> {
    match raw.trim() {
        "" | "workspace" => Ok(DavTrashScope::Workspace),
        "personal" => Ok(DavTrashScope::Personal),
        _ => {
            Err(AppError::bad_request("scope must be workspace or personal")
                .with_parameter("scope"))
        }
    }
}

/// The deleted cards of a board
///
/// One page of the board's cards that are in the trash, each with its identifier, its
/// title, when it was deleted and by whom; `batchRestoreCards` brings one back until the
/// trash is emptied of it. A card that went with the block it was on (another card, a
/// view) comes back with that block, and is not listed. For the board's editors. The
/// last deleted first; the pages cut that order.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/trash/cards",
    operation_id = "getDeletedCards",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, Page, PerPage),
    responses((status = 200, description = "The deleted cards of the page.", body = Vec<DeletedItem>)),
)]
async fn handle_get_deleted_cards(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &board_id,
        ContainerPermission::ManageCards,
        "access denied to the trash of the board",
    )
    .await?;
    let page = query.into_list_page()?;
    Ok(json_response(&ws.app.deleted_cards(&board_id, page).await?))
}

/// The deleted boards of a workspace
///
/// One page of the workspace's boards that are in the trash and that the user was an admin
/// of when they were deleted, or every one of them for an administrator of the
/// workspace, which is who `restoreContainer` lets bring them back: each
/// with its identifier, its title, when it was deleted and by whom. The last deleted
/// first; the pages cut that order. For users of the workspace.
///
/// The wikis in the trash are in the same list, which go there and come back as boards
/// do (`deleteContainer`, `restoreContainer`): each entry says its `kind`.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trash/containers",
    operation_id = "getDeletedContainers",
    tag = tag::CONTAINERS,
    params(WorkspaceId, Page, PerPage),
    responses((status = 200, description = "The deleted boards of the page.", body = Vec<DeletedItem>)),
)]
async fn handle_get_deleted_containers(
    InContainer(ws): InContainer,
    QueryParams(query): QueryParams<PagingQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let page = query.into_list_page()?;
    Ok(json_response(
        &ws.app
            .deleted_containers(&ws.workspace_id, &ws.caller.user_id, ws.role, page)
            .await?,
    ))
}

/// Permanently delete a trashed board, wiki, course, diary, or trip
///
/// Removes the container permanently from Trash, decrementing blob reference counts,
/// freeing organization storage quota, and deleting unreferenced storage objects after commit.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trash/containers/{containerId}",
    operation_id = "purgeDeletedContainer",
    tag = tag::CONTAINERS,
    params(WorkspaceId, ContainerId),
    responses((status = 204, description = "The trashed container was permanently deleted.")),
)]
async fn handle_purge_deleted_container(
    InContainer(ws): InContainer,
    Path((_, container_id)): Path<(String, String)>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    ws.app
        .purge_deleted_container(&ws.workspace_id, &container_id, &ws.caller.user_id, ws.role)
        .await?;
    Ok(no_content())
}

/// Empty workspace Trash
///
/// Permanently purges all trashed containers accessible to the caller in this workspace
/// (and for workspace admins or personal space owners, all trashed blocks and WebDAV files),
/// freeing organization storage quota and deleting unreferenced blobs post-commit.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trash",
    operation_id = "emptyWorkspaceTrash",
    tag = tag::CONTAINERS,
    params(WorkspaceId),
    responses((status = 200, description = "Summary of permanently purged items.", body = EmptyTrashResult)),
)]
async fn handle_empty_workspace_trash(InContainer(ws): InContainer) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let result = ws
        .app
        .empty_workspace_trash(&ws.workspace_id, ws.kind, &ws.caller.user_id, ws.role)
        .await?;
    Ok(json_response(&result))
}

/// List soft-deleted WebDAV files and folders in Trash
///
/// Top-level soft-deleted WebDAV files and folders in the workspace or personal drive.
/// The last deleted first; the pages cut that order.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/trash/files",
    operation_id = "getDeletedDavNodes",
    tag = tag::FILES,
    params(WorkspaceId, TrashDavScope, Page, PerPage),
    responses((status = 200, description = "Top-level trashed WebDAV files and folders.", body = Vec<DeletedDavItem>)),
)]
async fn handle_get_deleted_dav_nodes(
    InContainer(ws): InContainer,
    QueryParams(query): QueryParams<DavTrashListQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let scope = parse_dav_trash_scope(&query.scope)?;
    let page = PagingQuery {
        page: query.page,
        per_page: query.per_page,
    }
    .into_list_page()?;
    let items = ws
        .app
        .deleted_dav_nodes(
            &ws.workspace_id,
            ws.kind,
            &ws.caller.user_id,
            ws.role,
            scope,
            page,
        )
        .await?;
    Ok(json_response(&items))
}

/// Restore a soft-deleted WebDAV file or folder from Trash
///
/// Validates that the parent folder is live (409 with reason `parent_in_trash` otherwise)
/// and no live sibling shares the same canonical name (409 with reason `name_conflict`
/// otherwise).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/trash/files/{nodeId}/restore",
    operation_id = "restoreDeletedDavNode",
    tag = tag::FILES,
    params(WorkspaceId, DavNodeId, TrashDavScope),
    responses((status = 204, description = "The WebDAV file or folder was restored.")),
)]
async fn handle_restore_deleted_dav_node(
    InContainer(ws): InContainer,
    Path((_, node_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<DavTrashScopeQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let scope = parse_dav_trash_scope(&query.scope)?;
    ws.app
        .restore_deleted_dav_node(
            &ws.workspace_id,
            ws.kind,
            &ws.caller.user_id,
            ws.role,
            scope,
            &node_id,
        )
        .await?;
    Ok(no_content())
}

/// Permanently delete a soft-deleted WebDAV file or folder from Trash
///
/// Decrements blob reference counts under `FOR UPDATE`, frees organization storage quota,
/// and deletes unreferenced storage objects after commit.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/trash/files/{nodeId}",
    operation_id = "purgeDeletedDavNode",
    tag = tag::FILES,
    params(WorkspaceId, DavNodeId, TrashDavScope),
    responses((status = 204, description = "The trashed WebDAV file or folder was permanently deleted.")),
)]
async fn handle_purge_deleted_dav_node(
    InContainer(ws): InContainer,
    Path((_, node_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<DavTrashScopeQuery>,
) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let scope = parse_dav_trash_scope(&query.scope)?;
    ws.app
        .purge_deleted_dav_node(
            &ws.workspace_id,
            ws.kind,
            &ws.caller.user_id,
            ws.role,
            scope,
            &node_id,
        )
        .await?;
    Ok(no_content())
}
