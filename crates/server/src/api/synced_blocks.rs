//! HTTP routes for workspace-scoped bi-directional synced blocks
//! (`/api/v1/w/{workspaceId}/synced-blocks`).

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::synced_block::{
    AttachSyncedBlockUsageRequest, CreateSyncedBlockRequest, SyncedBlockView,
    UpdateSyncedBlockRequest,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::contract::params::{BlockId, MemberWorkspaceId, SyncedBlockId};
use super::contract::tag;
use super::workspace::InLinked;
use super::{ApiResult, created, json_response, no_content};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_create_synced_block))
        .routes(routes!(
            handle_get_synced_block,
            handle_update_synced_block,
            handle_delete_synced_block
        ))
        .routes(routes!(handle_attach_synced_block_usage))
        .routes(routes!(handle_detach_synced_block_usage))
}

/// Create a bi-directional synced block
///
/// Creates a workspace-scoped synced block owned by `sourceContainerId` (wiki, board, or
/// course — never a diary). Requires `Edit` permission on `sourceContainerId`. Bounded
/// to 200 synced blocks per workspace (409 `synced_block_limit`) and 512 KiB per body;
/// nested `syncedBlock` nodes are refused (400 `nested_synced_block`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/synced-blocks",
    operation_id = "createSyncedBlock",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId),
    request_body(content = CreateSyncedBlockRequest, description = "Source container, initial body, and optional initial host block."),
    responses((status = 201, description = "The created synced block.", body = SyncedBlockView)),
)]
async fn handle_create_synced_block(InLinked(ws): InLinked, body: Bytes) -> ApiResult {
    let request: CreateSyncedBlockRequest = decode_object(&body)?;
    let view = ws
        .app
        .create_synced_block(&ws.workspace_id, &ws.caller.user_id, request)
        .await?;
    Ok(created(&view))
}

/// Read a synced block and its caller-readable host locations
///
/// Verifies `View` permission on `sourceContainerId` — callers without access receive a
/// uniform 404 with zero title or content leak. The returned `usages` array lists only
/// host containers readable by the caller.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/synced-blocks/{syncedBlockId}",
    operation_id = "getSyncedBlock",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId, SyncedBlockId),
    responses((status = 200, description = "Synced block content, edit capability, version, and readable usages.", body = SyncedBlockView)),
)]
async fn handle_get_synced_block(
    InLinked(ws): InLinked,
    Path((_, synced_block_id)): Path<(String, String)>,
) -> ApiResult {
    let view = ws
        .app
        .get_synced_block(&ws.workspace_id, &ws.caller.user_id, &synced_block_id)
        .await?;
    Ok(json_response(&view))
}

/// Update a synced block's content with optimistic concurrency
///
/// Verifies `Edit` permission on `sourceContainerId` and checks `expectedVersion`,
/// failing with 409 `version_conflict` on concurrent writes. Broadcasts a live
/// `syncedBlockChanged` WebSocket event to authorized workspace listeners so open tabs
/// refresh immediately.
#[utoipa::path(
    put,
    path = "/w/{workspaceId}/synced-blocks/{syncedBlockId}",
    operation_id = "updateSyncedBlock",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId, SyncedBlockId),
    request_body(content = UpdateSyncedBlockRequest, description = "Replacement body and expected optimistic concurrency version."),
    responses((status = 200, description = "The updated synced block with incremented version.", body = SyncedBlockView)),
)]
async fn handle_update_synced_block(
    InLinked(ws): InLinked,
    Path((_, synced_block_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let request: UpdateSyncedBlockRequest = decode_object(&body)?;
    let view = ws
        .app
        .update_synced_block(
            &ws.workspace_id,
            &ws.caller.user_id,
            &synced_block_id,
            request,
        )
        .await?;
    Ok(json_response(&view))
}

/// Record a host block embedding a synced block
///
/// Records or refreshes a usage link between `syncedBlockId` and a wiki page, board card,
/// or course unit (never a diary). Requires `View` on the synced block's source container
/// and `Edit` on the host container.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/synced-blocks/{syncedBlockId}/usages",
    operation_id = "attachSyncedBlockUsage",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId, SyncedBlockId),
    request_body(content = AttachSyncedBlockUsageRequest, description = "Target host container and block embedding the synced block."),
    responses((status = 204, description = "Usage link recorded.")),
)]
async fn handle_attach_synced_block_usage(
    InLinked(ws): InLinked,
    Path((_, synced_block_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let request: AttachSyncedBlockUsageRequest = decode_object(&body)?;
    ws.app
        .attach_synced_block_usage(
            &ws.workspace_id,
            &ws.caller.user_id,
            &synced_block_id,
            request,
        )
        .await?;
    Ok(no_content())
}

/// Remove a host block usage link when detaching a synced block
///
/// Removes the usage record for `blockId` on `syncedBlockId`. Requires `Edit` on either
/// the host container or the synced block's source container.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/synced-blocks/{syncedBlockId}/usages/{blockId}",
    operation_id = "detachSyncedBlockUsage",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId, SyncedBlockId, BlockId),
    responses((status = 204, description = "Usage link removed.")),
)]
async fn handle_detach_synced_block_usage(
    InLinked(ws): InLinked,
    Path((_, synced_block_id, block_id)): Path<(String, String, String)>,
) -> ApiResult {
    ws.app
        .detach_synced_block_usage(
            &ws.workspace_id,
            &ws.caller.user_id,
            &synced_block_id,
            &block_id,
        )
        .await?;
    Ok(no_content())
}

/// Delete a synced block
///
/// Removes a synced block and all of its usage links. Requires `Edit` permission on
/// `sourceContainerId` and broadcasts a live deletion event to authorized listeners.
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/synced-blocks/{syncedBlockId}",
    operation_id = "deleteSyncedBlock",
    tag = tag::SYNCED_BLOCKS,
    params(MemberWorkspaceId, SyncedBlockId),
    responses((status = 204, description = "Synced block deleted.")),
)]
async fn handle_delete_synced_block(
    InLinked(ws): InLinked,
    Path((_, synced_block_id)): Path<(String, String)>,
) -> ApiResult {
    ws.app
        .delete_synced_block(&ws.workspace_id, &ws.caller.user_id, &synced_block_id)
        .await?;
    Ok(no_content())
}
