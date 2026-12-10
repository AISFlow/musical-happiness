//! Database card templates HTTP API under `/w/{workspaceId}/boards/{boardId}/card-templates`.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::Card;
use fvoci_model::board_template::{
    BoardCardTemplate, BoardCardTemplatePatch, InstantiateCardTemplateRequest, NewBoardCardTemplate,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::contract::params::{BoardId, CardTemplateId, MemberWorkspaceId};
use super::contract::tag;
use super::workspace::InWorkspace;
use super::{ApiResult, created, decode_object, json_response, no_content};
use crate::app::App;
use crate::app::board_templates::{
    INSTANTIATE_CARD_TEMPLATE_DENIED, MANAGE_CARD_TEMPLATES_DENIED, VIEW_CARD_TEMPLATES_DENIED,
};
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_list_board_card_templates,
            handle_create_board_card_template
        ))
        .routes(routes!(
            handle_get_board_card_template,
            handle_update_board_card_template,
            handle_delete_board_card_template
        ))
        .routes(routes!(handle_instantiate_board_card_template))
}

/// List database card templates of a board
///
/// Returns every card template defined on `boardId`, default template first then oldest
/// first. Available to board viewers and above. Non-board containers (wikis, diaries,
/// courses, trips) and board templates answer 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates",
    operation_id = "listBoardCardTemplates",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId),
    responses((status = 200, description = "The board's card templates.", body = Vec<BoardCardTemplate>)),
)]
async fn handle_list_board_card_templates(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(ContainerPermission::View, VIEW_CARD_TEMPLATES_DENIED)?;
    let templates = ws.app.list_board_card_templates(&on).await?;
    Ok(json_response(&templates))
}

/// Create a database card template on a board
///
/// Creates a reusable card template with pre-filled `titlePattern` (`{{date}}`, `{{week}}`),
/// `defaultProperties`, Markdown body (`<= 64 KiB`), optional default flag, and optional
/// recurring schedule (`daily`, `weekly`, `monthly` with IANA time zone). At most 30
/// templates per board. For board editors and admins (`ManageProperties`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates",
    operation_id = "createBoardCardTemplate",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId),
    request_body = NewBoardCardTemplate,
    responses((status = 201, description = "The created card template.", body = BoardCardTemplate)),
)]
async fn handle_create_board_card_template(
    ws: InWorkspace,
    Path((_, board_id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(
        ContainerPermission::ManageProperties,
        MANAGE_CARD_TEMPLATES_DENIED,
    )?;
    let input: NewBoardCardTemplate = decode_object(&body)?;
    let template = ws.app.create_board_card_template(&on, &input).await?;
    Ok(created(&template))
}

/// Get one database card template of a board
///
/// Reads a single card template by identifier on `boardId`. Available to board viewers
/// and above; returns 404 if the template belongs to another board or does not exist.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates/{templateId}",
    operation_id = "getBoardCardTemplate",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, CardTemplateId),
    responses((status = 200, description = "The card template.", body = BoardCardTemplate)),
)]
async fn handle_get_board_card_template(
    ws: InWorkspace,
    Path((_, board_id, template_id)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(ContainerPermission::View, VIEW_CARD_TEMPLATES_DENIED)?;
    let template = ws.app.get_board_card_template(&on, &template_id).await?;
    Ok(json_response(&template))
}

/// Update a database card template on a board
///
/// Applies a partial patch to `templateId` on `boardId`. Setting `isDefault: true` clears
/// any previous default template on the board atomically. Setting `recurrence: null`
/// disables recurring auto-creation. For board editors and admins (`ManageProperties`).
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates/{templateId}",
    operation_id = "updateBoardCardTemplate",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, CardTemplateId),
    request_body = BoardCardTemplatePatch,
    responses((status = 200, description = "The updated card template.", body = BoardCardTemplate)),
)]
async fn handle_update_board_card_template(
    ws: InWorkspace,
    Path((_, board_id, template_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(
        ContainerPermission::ManageProperties,
        MANAGE_CARD_TEMPLATES_DENIED,
    )?;
    let patch: BoardCardTemplatePatch = decode_object(&body)?;
    let template = ws
        .app
        .update_board_card_template(&on, &template_id, &patch)
        .await?;
    Ok(json_response(&template))
}

/// Delete a database card template from a board
///
/// Permanently removes `templateId` from `boardId`. Existing cards previously created
/// from the template are unaffected. For board editors and admins (`ManageProperties`).
#[utoipa::path(
    delete,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates/{templateId}",
    operation_id = "deleteBoardCardTemplate",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, CardTemplateId),
    responses((status = 204, description = "The card template is deleted.")),
)]
async fn handle_delete_board_card_template(
    ws: InWorkspace,
    Path((_, board_id, template_id)): Path<(String, String, String)>,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(
        ContainerPermission::ManageProperties,
        MANAGE_CARD_TEMPLATES_DENIED,
    )?;
    ws.app.delete_board_card_template(&on, &template_id).await?;
    Ok(no_content())
}

/// Instantiate a new card from a database card template
///
/// Atomically creates a new card on `boardId` from `templateId`, substituting
/// `{{date}}` / `{{week}}` in `titlePattern`, merging `defaultProperties` with any
/// request overrides, parsing `bodyMarkdown`, allocating the board's next card number
/// (`cardKey`), syncing two-way relations, and running board automations. For board
/// editors and admins (`ManageCards`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/card-templates/{templateId}/instantiate",
    operation_id = "instantiateBoardCardTemplate",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, CardTemplateId),
    request_body = InstantiateCardTemplateRequest,
    responses((status = 201, description = "The newly created card.", body = Card)),
)]
async fn handle_instantiate_board_card_template(
    ws: InWorkspace,
    Path((_, board_id, template_id)): Path<(String, String, String)>,
    body: Bytes,
) -> ApiResult {
    let on = ws.app.reach(&ws.caller.user_id, &board_id).await?;
    on.require(
        ContainerPermission::ManageCards,
        INSTANTIATE_CARD_TEMPLATE_DENIED,
    )?;
    let request: InstantiateCardTemplateRequest = if body.is_empty() {
        InstantiateCardTemplateRequest::default()
    } else {
        decode_object(&body)?
    };
    let card = ws
        .app
        .instantiate_board_card_template(&on, &template_id, &request)
        .await?;
    Ok(created(&card))
}
