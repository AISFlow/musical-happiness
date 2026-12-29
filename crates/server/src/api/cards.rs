//! Cards: the card view of blocks of type `card`.

mod handlers;

pub(super) use handlers::routes;

use axum::body::Bytes;
use fvoci_model::{Block, BlockType, Card, CardPatch, CardWithReactions, CompactCard};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::query::{int_param, paging_from_strings};
use super::workspace::InWorkspace;

use super::{BLOCK_FIELDS, TRUE};
use super::{decode_with_document, require_container_permission, require_permission_through};
use crate::app::{
    App, CREATE_CARD_DENIED, CardPreviews, CardsFilter, CardsOrder, CardsUnder, ChangeNotification,
    NewCardRequest, PATCH_CARD_DENIED, Reached,
};
use crate::error::{AppError, OrMissing};
use crate::permissions::ContainerPermission;

/// How a card's body is given (`format`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum BodyFormatValue {
    #[default]
    Json,
    Markdown,
}

/// The query of what is read with its body as `format` says (`getCard`, `getPage`,
/// `getUnit`).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct BodyQuery {
    pub(super) format: BodyFormatValue,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CardsListQuery {
    pub(super) page: String,
    pub(super) per_page: String,
    pub(super) preview: String,
    pub(super) q: String,
    pub(super) parent_id: String,
    pub(super) assignee_id: String,
    pub(super) property_id: String,
    pub(super) property_value: String,
    pub(super) updated_since: String,
    pub(super) sort: String,
    pub(super) compact: String,
}

impl CardsListQuery {
    /// Which cards the query asks for, `me` being `user_id`.
    fn filter(&self, user_id: &str) -> Result<CardsFilter, AppError> {
        let given = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let value = match (given(&self.property_id), given(&self.property_value)) {
            (Some(property), Some(value)) => Some((property, value)),
            (None, None) => None,
            (_, None) => {
                return Err(refused_parameter(
                    "propertyValue",
                    "is sent with propertyId",
                ));
            }
            (None, _) => {
                return Err(refused_parameter(
                    "propertyId",
                    "is sent with propertyValue",
                ));
            }
        };
        let order = match self.sort.as_str() {
            "" | "created_asc" => CardsOrder::CreatedFirst,
            "updated_desc" => CardsOrder::UpdatedLast,
            "number_asc" => CardsOrder::Numbered,
            _ => {
                return Err(refused_parameter(
                    "sort",
                    "is created_asc, updated_desc or number_asc",
                ));
            }
        };
        Ok(CardsFilter {
            text: given(&self.q),
            under: match self.parent_id.as_str() {
                "" => None,
                "root" => Some(CardsUnder::Top),
                parent => Some(CardsUnder::Card(parent.to_owned())),
            },
            given_to: match self.assignee_id.as_str() {
                "" => None,
                "me" => Some(user_id.to_owned()),
                user => Some(user.to_owned()),
            },
            value,
            updated_since: given(&self.updated_since)
                .map(|since| int_param(&since, "updatedSince", 0))
                .transpose()?,
            order,
        })
    }
}

fn refused_parameter(name: &str, rule: &str) -> AppError {
    AppError::bad_request(format_args!("the `{name}` parameter {rule}")).with_parameter(name)
}

/// The cards of a page of a board, whole or in short (`compact=true`).
#[derive(Debug, Serialize, ToSchema)]
#[serde(untagged)]
pub(crate) enum CardsOfPage {
    /// The cards.
    Whole(Vec<Card>),
    /// The cards in short.
    Compact(Vec<CompactCard>),
}

/// Returns the card with the given identifier for a handler of `/cards/{cardId}`, if
/// the user has the permission on the card's board: its block, read once.
///
/// The path names a card and no board. So for a user who may not read the card's board
/// there is no such card, and neither is there for anyone if the block is no card.
pub(super) async fn card_with_permission(
    app: &App,
    user_id: &str,
    card_id: &str,
    permission: ContainerPermission,
    denial: &str,
) -> Result<Block, AppError> {
    let (_, block) = card_reached(app, user_id, card_id, permission, denial).await?;
    Ok(block)
}

/// The card's board as the user reached it and the card, as [`card_with_permission`]
/// finds them: for a route that writes the card, which the board's [`Reached`] is asked
/// for.
pub(super) async fn card_reached(
    app: &App,
    user_id: &str,
    card_id: &str,
    permission: ContainerPermission,
    denial: &str,
) -> Result<(Reached, Block), AppError> {
    const WHAT: &str = "card";
    let block = app.block(card_id).await.or_missing(WHAT)?;
    let on = app.reach(user_id, &block.container_id).await?;
    on.require_through(permission, denial, WHAT)?;
    if block.block_type != BlockType::Card {
        return Err(AppError::not_found(WHAT));
    }
    Ok((on, block))
}

/// Makes the card `body` describes, as `createCard` takes it, on the board `board_id`
/// of the workspace `ws` was entered for.
///
/// # Errors
///
/// As `createCard` answers.
pub(super) async fn create_card_from(
    ws: &InWorkspace,
    board_id: &str,
    body: &Bytes,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    let on = ws.app.reach(&ws.caller.user_id, board_id).await?;
    // Asked before the body is read, as every route asks.
    on.require(ContainerPermission::ManageCards, CREATE_CARD_DENIED)?;
    let (card, document): (Card, _) = decode_with_document(body)?;
    create_card_as(ws, &on, NewCardRequest { card, document }, notification).await
}

/// Makes the card `request` describes on the board `board_id`, as `createCard` does with
/// the body it read: for what writes as the route does.
///
/// # Errors
///
/// As `createCard` answers.
pub(super) async fn create_card_with(
    ws: &InWorkspace,
    board_id: &str,
    request: NewCardRequest,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    let on = ws.app.reach(&ws.caller.user_id, board_id).await?;
    create_card_as(ws, &on, request, notification).await
}

/// Makes the card `request` describes on the board `on` reached ([`App::create_card_on`]),
/// for `createCard` and for what writes as it does.
///
/// # Errors
///
/// As `createCard` answers.
pub(super) async fn create_card_as(
    ws: &InWorkspace,
    on: &Reached,
    request: NewCardRequest,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    // What the store refuses of the card's values it names as the block's `fields`.
    let card = ws
        .app
        .create_card_on(on, request, notification)
        .await
        .map_err(|error| error.moved(BLOCK_FIELDS, "/properties"))?;
    let (board_id, user_id) = (on.container_id(), on.user_id());
    tracing::debug!(board_id, card_id = %card.id, user_id, "CreateCard");
    Ok(card)
}

/// The cards of the board `board_id` that `query` chooses, as `getCards` describes
/// them, for whoever reads the board; whole, whatever `compact` says.
///
/// # Errors
///
/// As `getCards` answers.
pub(super) async fn cards_of_board(
    ws: &InWorkspace,
    board_id: &str,
    query: &CardsListQuery,
) -> Result<Vec<Card>, AppError> {
    let user_id = &ws.caller.user_id;
    require_container_permission(
        &ws.app,
        user_id,
        board_id,
        ContainerPermission::View,
        "access denied to fetch cards",
    )
    .await?;
    let filter = query.filter(user_id)?;
    let cards = if filter.is_everything() {
        cards_page(&ws.app, board_id, query).await?
    } else {
        let page = paging_from_strings(&query.page, &query.per_page)?;
        ws.app
            .filtered_cards(board_id, &filter, page, previews_of(query))
            .await?
    };
    tracing::debug!(board_id, user_id, count = cards.len(), "GetCards");
    Ok(cards)
}

/// The page of the board's cards that the query of a request asks for, as `getCards`
/// describes it; for whoever may read the board.
pub(super) async fn cards_page(
    app: &App,
    board_id: &str,
    query: &CardsListQuery,
) -> Result<Vec<Card>, AppError> {
    let page = paging_from_strings(&query.page, &query.per_page)?;
    app.cards_for_board(board_id, page, previews_of(query))
        .await
}

fn previews_of(query: &CardsListQuery) -> CardPreviews {
    if query.preview == TRUE {
        CardPreviews::With
    } else {
        CardPreviews::Without
    }
}

/// Changes the card `card_id` as `body` says, as `patchCard` takes it, for whoever
/// entered its workspace as `ws`.
///
/// # Errors
///
/// As `patchCard` answers.
pub(super) async fn patch_card_from(
    ws: &InWorkspace,
    card_id: &str,
    body: &Bytes,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    let user_id = ws.caller.user_id.as_str();
    let editing = ContainerPermission::ManageCards;
    let (on, card) = card_reached(&ws.app, user_id, card_id, editing, PATCH_CARD_DENIED).await?;
    // The block, read to check the permission, is the card as it was.
    let (mut patch, document): (CardPatch, _) = decode_with_document(body)?;
    patch.body = document;
    patch_card_as(ws, &on, &card, patch, notification).await
}

/// Changes the card `card_id` as `patch` says, as `patchCard` does with the body it read:
/// for what writes as the route does.
///
/// # Errors
///
/// As `patchCard` answers.
pub(super) async fn patch_card_with(
    ws: &InWorkspace,
    card_id: &str,
    patch: CardPatch,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    let user_id = ws.caller.user_id.as_str();
    let editing = ContainerPermission::ManageCards;
    let (on, card) = card_reached(&ws.app, user_id, card_id, editing, PATCH_CARD_DENIED).await?;
    patch_card_as(ws, &on, &card, patch, notification).await
}

/// Changes `card` of the board `on` reached as `patch` says ([`App::patch_card_on`]),
/// as the agent of the caller's token if one writes, for `patchCard` and for what
/// writes as it does.
///
/// # Errors
///
/// As `patchCard` answers.
pub(super) async fn patch_card_as(
    ws: &InWorkspace,
    on: &Reached,
    card: &Block,
    patch: CardPatch,
    notification: ChangeNotification,
) -> Result<Card, AppError> {
    let patched = ws
        .app
        .patch_card_on(on, card, patch, notification, ws.caller.agent())
        .await
        .map_err(|error| error.moved(BLOCK_FIELDS, "/updatedProperties"))?;
    let user_id = on.user_id();
    tracing::debug!(board_id = %patched.board_id, card_id = %patched.id, user_id, "PatchCard");
    Ok(patched)
}

/// The card with the reactions to it, as `getCard` gives it.
///
/// # Errors
///
/// Returns the store's error.
async fn with_its_reactions(ws: &InWorkspace, card: Card) -> Result<CardWithReactions, AppError> {
    let reactions = ws.app.reactions_to(&card.id).await?;
    Ok(CardWithReactions { card, reactions })
}

/// The card `card_id`, with its body as `format` says, as `getCard` gives it.
///
/// # Errors
///
/// As `getCard` answers.
pub(super) async fn card_read(
    ws: &InWorkspace,
    card_id: &str,
    format: BodyFormatValue,
) -> Result<Card, AppError> {
    let user_id = ws.caller.user_id.as_str();
    let block = card_with_permission(
        &ws.app,
        user_id,
        card_id,
        ContainerPermission::View,
        "access denied to fetch card",
    )
    .await?;
    let mut card = ws.app.card_of_block(&block).await?;
    if format == BodyFormatValue::Markdown {
        ws.app
            .put_card_in_markdown(ws.markdown_reader(), &mut card)
            .await?;
    }
    tracing::debug!(board_id = %card.board_id, card_id = %card.id, user_id, "GetCard");
    Ok(card)
}

/// The card of the board `board_id` that has `number`, as `getCardByNumber` gives it.
///
/// # Errors
///
/// As `getCardByNumber` answers.
pub(super) async fn card_by_number_read(
    ws: &InWorkspace,
    board_id: &str,
    number: &str,
) -> Result<Card, AppError> {
    const WHAT: &str = "card";
    let user_id = ws.caller.user_id.as_str();
    let denial = "access denied to fetch card";
    let view = ContainerPermission::View;
    require_permission_through(&ws.app, user_id, board_id, view, denial, WHAT).await?;
    // A number as `Card.number` writes it, so that a card has one path: not `+7` or `07`.
    let number = number
        .parse::<u32>()
        .ok()
        .filter(|parsed| parsed.to_string() == number)
        .ok_or_else(|| AppError::not_found(WHAT))?;
    let block = ws
        .app
        .card_by_number(board_id, number)
        .await?
        .ok_or_else(|| AppError::not_found(WHAT))?;
    let card = ws.app.card_of_block(&block).await?;
    tracing::debug!(board_id, card_id = %card.id, user_id, "GetCardByNumber");
    Ok(card)
}
