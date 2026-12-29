//! The card routes and their handlers. What they do, which other routes do as well, is
//! the module above.

use axum::body::Bytes;
use axum::extract::Path;
use fvoci_model::{
    BodyVersion, BodyVersionContent, Card, CardPatch, CardPreviewEntry, CardWithReactions,
    CompactCard, KeptBodyVersion,
};

use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::super::contract::bodies::NewCard;
use super::super::contract::params::MemberWorkspaceId;
use super::super::contract::params::{
    BoardId, BodyFormat, BodyVersionNumber, CardAssignee, CardId, CardNumber, CardParent,
    CardPropertyId, CardPropertyValue, CardSort, CardText, Compact, DisableNotify, Page, PerPage,
    Preview, UpdatedSince,
};
use super::super::contract::tag;
use super::super::query::{DisableNotifyQuery, QueryParams};
use super::super::workspace::InWorkspace;
use super::super::{Delegated, Read, Write};

use super::super::body_versions::{
    body_version_of, body_versions_of, keep_body_version_of, restore_body_version_of,
};
use super::super::items::{CardItem, ItemOf};
use super::super::require_container_permission;
use super::super::{ApiResult, TRUE, created, json_response};
use crate::app::App;
use crate::permissions::ContainerPermission;

use super::{
    BodyQuery, CardsListQuery, CardsOfPage, card_by_number_read, card_read, cards_of_board,
    create_card_from, patch_card_from, with_its_reactions,
};

pub(in crate::api) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_create_card, handle_get_cards))
        .routes(routes!(handle_get_card_previews))
        .routes(routes!(handle_get_card, handle_patch_card))
        .routes(routes!(handle_get_card_by_number))
        .routes(routes!(
            handle_get_card_body_versions,
            handle_keep_card_body_version
        ))
        .routes(routes!(handle_get_card_body_version))
        .routes(routes!(handle_restore_card_body_version))
}

/// Make a card
///
/// The server chooses the identifier, the creator and the times. For editors.
///
/// `parentId` places an ordinary card below another live, non-template card of the same
/// board, at most three levels deep (top-level = 1, child = 2, grandchild = 3); empty,
/// `null`, or omitted makes a top-level card. Template cards (`isTemplate: true`) cannot
/// have a parent or sub-cards. Invalid parents or cycles answer 400 at `/parentId`
/// (depth > 3 with reason `card_too_deep` and `limit: 3`).
///
/// `recurrence` makes the card repeat, only on a board with a `doneWhen` and a
/// `dueDatePropertyId`: elsewhere 400 at `/recurrence` with reason
/// `recurrence_needs_board_rules`.
/// A template keeps its recurrence and makes no next card.
///
/// A board has at most 10000 cards that are no templates (sub-cards counted, those in
/// the trash not): one more is 400 with the reason `too_many_cards` and the `limit`, as
/// is the completion of a card that repeats whose next card would be one more. A template
/// is not counted, so a full board still takes one. A new card that comes without an
/// `order` goes last in the board's manual order.
///
/// The value of a card relation property (of the `type` `relation`) is `null` or a list
/// of relation link objects (`{"card": "<cardId>", "kind": "fs" | "ss" | "ff" | "sf",
/// "lagDays": -3650..=3650}`), naming other cards of the board, in the trash or not,
/// each once (even if `kind` differs), at most 50 (a value over it from before may be
/// written with fewer of its cards, not with another). `kind` defaults to `"fs"` and
/// `lagDays` defaults to `0` when omitted, unknown fields and plain string arrays are
/// refused with 400, and stored links always include all three fields normalized. Any
/// other refusal is 400 with the reason `relation_not_a_list`, `relation_to_itself`,
/// `relation_repeated`, `relation_too_many` (with the `limit`), `relation_not_a_card`
/// (a block of the board that is no card), `relation_cycle` (ordering dependencies form
/// a cycle on the board) or `relation_card_not_found`: no card of that
/// identifier on the board, which is also the answer for a card of another board. Every
/// write of a card checks so (`createCard`, `patchCard`, `batchPatchCards`)
/// the values it changes, and does not ask again for a card that a value named before.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/boards/{boardId}/cards",
    operation_id = "createCard",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, DisableNotify),
    request_body = NewCard,
    responses((status = 201, description = "The card that was made.", body = Card)),
)]
async fn handle_create_card(
    Delegated(ws, ..): Delegated<Write, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<DisableNotifyQuery>,
    body: Bytes,
) -> ApiResult {
    let card = create_card_from(&ws, &board_id, &body, query.notification()).await?;
    Ok(created(&card))
}

/// The cards of a board
///
/// One page of the board's cards, for the board's members. Oldest first; the pages cut
/// that order. With `preview=true` each card has its `preview` (the first image and the beginning of the
/// text of its body), which a list without it leaves out.
///
/// `q`, `parentId`, `assigneeId`, `propertyId` with `propertyValue` and `updatedSince`
/// choose the cards the page is of, all of them that are sent; `sort` orders them
/// otherwise. With `compact=true` each card is given in short (`CompactCard`).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/cards",
    operation_id = "getCards",
    tag = tag::CARDS,
    params(
        MemberWorkspaceId,
        BoardId,
        Page,
        PerPage,
        Preview,
        CardText,
        CardParent,
        CardAssignee,
        CardPropertyId,
        CardPropertyValue,
        UpdatedSince,
        CardSort,
        Compact
    ),
    responses((status = 200, description = "The cards of the page.", body = CardsOfPage)),
)]
async fn handle_get_cards(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<CardsListQuery>,
) -> ApiResult {
    let cards = cards_of_board(&ws, &board_id, &query).await?;
    if query.compact == TRUE {
        let compact = cards.into_iter().map(CompactCard::from).collect();
        return Ok(json_response(&CardsOfPage::Compact(compact)));
    }
    Ok(json_response(&CardsOfPage::Whole(cards)))
}

/// What a gallery shows of the cards of a board
///
/// For whoever reads the board: of each card that is no template and whose body has an
/// image or text, what `getCards` with `preview=true` gives as its `preview` (the file of
/// the body's first image, which `getFile` gives, and the beginning of its text), and
/// nothing else of the card. A card without either is left out. Oldest first, all of
/// them at once: read from what was worked out of each body when it was stored, without
/// reading a body.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/card-previews",
    operation_id = "getBoardCardPreviews",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId),
    responses((status = 200, description = "The previews of the board's cards.", body = Vec<CardPreviewEntry>)),
)]
async fn handle_get_card_previews(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id)): Path<(String, String)>,
) -> ApiResult {
    require_container_permission(
        &ws.app,
        &ws.caller.user_id,
        &board_id,
        ContainerPermission::View,
        "access denied to fetch cards",
    )
    .await?;
    let previews = ws.app.card_previews(&board_id).await?;
    Ok(json_response(&previews))
}

/// Change a card
///
/// For editors of the card's board. To a user who is no member of that board there is
/// no such card. The relation values it changes are checked as `createCard` says.
/// `parentId` reparents the card within the same board (empty or `null` moves it to the
/// top level; left out keeps its current parent), checked for cycles and maximum depth 3
/// including any sub-cards below it (400 at `/parentId`, `card_too_deep` when depth > 3).
///
/// `recurrence` is checked as `createCard` says (`null` makes the card stop repeating). The
/// change that makes a card that repeats done makes its next card in the same write, once:
/// the card names it in `recurredTo` and hands it the recurrence.
///
/// `bodyMarkdown` writes the body whole from Markdown, as `getCard` with
/// `format=markdown` reads it: refused with 409 `complex_blocks_use_append` while the body
/// has blocks its Markdown does not hold as they are. With a personal API token a body
/// written whole (`body` or `bodyMarkdown`) is refused with 409 `room_has_active_editors`
/// while people may write in the card's body, as it would lose what they typed and have
/// not sent: `appendCardMarkdown` adds to it instead.
#[utoipa::path(
    patch,
    path = "/w/{workspaceId}/cards/{cardId}",
    operation_id = "patchCard",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId, DisableNotify),
    request_body = CardPatch,
    responses((status = 200, description = "The card as it is now.", body = Card)),
)]
async fn handle_patch_card(
    Delegated(ws, ..): Delegated<Write, InWorkspace>,
    Path((_, card_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<DisableNotifyQuery>,
    body: Bytes,
) -> ApiResult {
    let patched = patch_card_from(&ws, &card_id, &body, query.notification()).await?;
    Ok(json_response(&patched))
}

/// A card
///
/// For the members of the card's board, with its `reactions` where it has any. To a
/// user who is no member of it there is no such card.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/cards/{cardId}",
    operation_id = "getCard",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId, BodyFormat),
    responses((status = 200, description = "The card.", body = CardWithReactions)),
)]
async fn handle_get_card(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, card_id)): Path<(String, String)>,
    QueryParams(query): QueryParams<BodyQuery>,
) -> ApiResult {
    let card = card_read(&ws, &card_id, query.format).await?;
    Ok(json_response(&with_its_reactions(&ws, card).await?))
}

/// A card by its number
///
/// The card of the board that has the number (`Card.number`, as `#12` names the card),
/// for the members of the board, as `getCard` gives it. One answer, 404, says that there
/// is no such card, whatever the reason: no card of the board has the number (the card
/// is in the trash, is gone for good, or is a template of the board's cards), the
/// number is none, the board is one the user does not read (a private board they are
/// no member of, one they only manage, one they are no guest of), or is no board of
/// this workspace (of another workspace or organization, a wiki, or none at all).
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/boards/{boardId}/cards/by-number/{number}",
    operation_id = "getCardByNumber",
    tag = tag::CARDS,
    params(MemberWorkspaceId, BoardId, CardNumber),
    responses((status = 200, description = "The card.", body = CardWithReactions)),
)]
async fn handle_get_card_by_number(
    Delegated(ws, ..): Delegated<Read, InWorkspace>,
    Path((_, board_id, number)): Path<(String, String, String)>,
) -> ApiResult {
    let card = card_by_number_read(&ws, &board_id, &number).await?;
    Ok(json_response(&with_its_reactions(&ws, card).await?))
}

/// The versions kept of a card's body
///
/// The server keeps the body of a card as a version each time it changed: when the
/// last of those who wrote it since the newest version leaves it, at an interval
/// while it is edited on (its setting `collab_version_minutes`, ten minutes unless
/// set otherwise), and before and after a write of the whole body (`patchCard`). The
/// newest first, each with when it was kept and who wrote the body
/// up to it, without the bodies (`getCardBodyVersion`). The server keeps the newest
/// of them (its setting `collab_body_versions`, fifty unless set otherwise), so the
/// numbers may leave the lowest out. Empty for a card whose body never changed since
/// versions were kept. For the members of the card's board, whatever
/// their role; to a user who is no member of it there is no such card, and a reader by
/// the board's read token has no session to ask with. A card in the trash is not
/// there (404); its versions come back with it, and go when it is gone for good.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/cards/{cardId}/body-versions",
    operation_id = "getCardBodyVersions",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId),
    responses((status = 200, description = "The versions, the newest first.", body = Vec<BodyVersion>)),
)]
async fn handle_get_card_body_versions(
    Delegated(card, ..): Delegated<Read, ItemOf<CardItem>>,
) -> ApiResult {
    body_versions_of(card).await
}

/// Keep a card's body as a version now
///
/// Keeps the body the card has as a version, by hand (`cause` `manual`), as an editor
/// asks for one: what those who edit the card together typed is written to it first, so
/// that the version is their body of that moment, and what they see and type goes on as
/// it was. The version names who wrote the body since the one before, as every version
/// does, and is as of now; the caller is not named for asking. It counts with the
/// others against the versions kept, the oldest going. After it, the next version the
/// server keeps on its own is of what is typed after it.
///
/// Nothing is kept (`outcome` `unchanged`, `version` the newest) of a body that is the
/// card's newest version already, nor (`outcome` `recent`, `version` that one) within
/// a minute of a version kept by hand, the server then keeping what was typed since on
/// its own. For editors of the card's board, as `restoreCardBodyVersion` is (403 for
/// its other members); to a user who is no member of it there is no such card, and a
/// card in the trash is not there (404). 503 (`document_unavailable`) if what was typed
/// cannot be written to the card now.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/cards/{cardId}/body-versions",
    operation_id = "keepCardBodyVersion",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId),
    responses((status = 200, description = "What became of the body.", body = KeptBodyVersion)),
)]
async fn handle_keep_card_body_version(card: ItemOf<CardItem>) -> ApiResult {
    keep_body_version_of(card).await
}

/// A version kept of a card's body
///
/// The version with its body, as `getCard` gives a body. For whom
/// `getCardBodyVersions` is for. A number the card has no version of, or has none of
/// any more, is 404.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/cards/{cardId}/body-versions/{version}",
    operation_id = "getCardBodyVersion",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId, BodyVersionNumber),
    responses((status = 200, description = "The version.", body = BodyVersionContent)),
)]
async fn handle_get_card_body_version(
    Delegated(card, ..): Delegated<Read, ItemOf<CardItem>>,
) -> ApiResult {
    body_version_of(card).await
}

/// Go back to a version of a card's body
///
/// Writes the body of the version to the card again, as a write of the whole body by
/// the caller: those who edit the card together are sent the body as a new document
/// (`contracts/websocket.md`), the body it replaces is kept as a version first, with
/// what they typed, and the body written is the card's newest version, by the caller.
/// The versions before stay as they are. A card that has that body already is left as
/// it is. For editors of the card's board (403 for its other members); to a user who is
/// no member of it there is no such card. A number the card has no version of, or has
/// none of any more, is 404. A version whose body may not be stored any more, or names
/// a file (an image, a file block) the board no longer has, is 409.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/cards/{cardId}/body-versions/{version}/restore",
    operation_id = "restoreCardBodyVersion",
    tag = tag::CARDS,
    params(MemberWorkspaceId, CardId, BodyVersionNumber),
    responses((status = 200, description = "The card as it is now.", body = Card)),
)]
async fn handle_restore_card_body_version(card: ItemOf<CardItem>) -> ApiResult {
    restore_body_version_of(card).await
}
