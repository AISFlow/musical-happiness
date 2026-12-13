//! The values the server computes for a board's cards (`getBoardComputed`), and what a
//! formula would come to before it is stored (`previewBoardFormula`).

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::HeaderMap;
use fvoci_model::computed::{BoardComputed, FormulaPreview, FormulaPreviewRequest};
use fvoci_model::formula::ComputedValue;
use fvoci_model::{Card, ContainerKind};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::params::{BoardId, DeviceTimeZone, MemberWorkspaceId};
use super::super::contract::tag;
use super::super::workspace::InWorkspace;
use super::super::{ApiResult, Delegated, Read, decode_object, device, json_response};
use crate::app::{App, Device};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_get_board_computed))
        .routes(routes!(handle_preview_board_formula))
}

/// What a board reads to its reader is computed from (the formulas and rollups)
///
/// For each card of the board, the values of its `formula` and `rollup` properties as
/// the server computes them for the user, by card and by property: a property that comes
/// to nothing for a card is left out of it, and a card without any is left out. Dates
/// count in the user's time zone as `getAccountToday` reads it; a rollup of time entries
/// counts the user's own finished entries alone, as time entries are their owner's. A
/// value that cannot be computed tells why (`{"type": "error", "value":
/// "divisionByZero"}`). The cards are those `getCards` gives, without templates.
///
/// What is computed was checked when the board was stored: making or changing a board
/// (`createBoard`, `patchContainer`) is 400 at the property for a formula that cannot be
/// read or checked (the reason `invalid_formula`), a rollup of what it cannot gather
/// (`invalid_rollup`), and formulas and rollups that read each other in a circle
/// (`computed_cycle`).
///
/// For whoever may read the board, as `getCards` decides it (404 or 403 otherwise).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/computed",
    operation_id = "getBoardComputed",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, DeviceTimeZone),
    responses((status = 200, description = "The computed values of the board's cards.", body = BoardComputed)),
)]
async fn handle_get_board_computed(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult {
    readable(&ws, &board_id).await?;
    let computed = ws
        .app
        .board_computed(&ws.caller.user_id, &board_id, &device(&headers))
        .await?;
    Ok(json_response(&computed))
}

/// What a formula would come to on a board
///
/// Checks `formula` as the board would store it, as the formula of the property
/// `propertyId` (a formula property of the board) or of a new one, and answers the type
/// it comes to and its values on the board's 20 oldest cards (those where it comes to
/// something), computed as `getBoardComputed` computes them; or, for a formula that would
/// be refused, what is wrong and the character it is at (`error`). Adding a preview
/// formula past the board's computed-property cap is refused with 400 and the reason
/// `too_many_computed_properties` (naming `limit`). Nothing is stored.
///
/// For whoever may read the board, as `getBoardComputed` decides it.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/formula-preview",
    operation_id = "previewBoardFormula",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, DeviceTimeZone),
    request_body = FormulaPreviewRequest,
    responses((status = 200, description = "What the formula comes to, or what is wrong with it.", body = FormulaPreview)),
)]
async fn handle_preview_board_formula(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    readable(&ws, &board_id).await?;
    let request: FormulaPreviewRequest = decode_object(&body)?;
    let preview = ws
        .app
        .formula_preview(&ws.caller.user_id, &board_id, &device(&headers), &request)
        .await?;
    Ok(json_response(&preview))
}

/// Whether the caller may read the board: a wiki, a course or a trip computes nothing,
/// and answers as no board does.
async fn readable(ws: &InWorkspace, board_id: &str) -> Result<(), AppError> {
    let reached = ws.app.reach(&ws.caller.user_id, board_id).await?;
    let board = reached.require(ContainerPermission::View, "access denied to fetch cards")?;
    if board.kind != ContainerKind::Board {
        return Err(AppError::not_found("board"));
    }
    Ok(())
}

/// The computed values of `cards`, of the board `board_id`, as `getBoardComputed`
/// answers them to the caller with no device: by card, by property, each card's that
/// comes to something. The caller has read the cards.
///
/// # Errors
///
/// As `getBoardComputed` answers.
pub(crate) async fn computed_of_cards(
    ws: &InWorkspace,
    board_id: &str,
    cards: &[Card],
) -> Result<BTreeMap<String, BTreeMap<String, ComputedValue>>, AppError> {
    let mut computed = ws
        .app
        .board_computed(&ws.caller.user_id, board_id, &Device::default())
        .await?
        .cards;
    Ok(cards
        .iter()
        .filter_map(|card| computed.remove_entry(&card.id))
        .collect())
}
