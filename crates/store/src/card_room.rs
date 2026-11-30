//! The room a board has for cards ([`CARDS_PER_BOARD`]), and the place a card it takes
//! in gets in the board's manual order.
//!
//! Every write that adds an ordinary card to a board holds the board
//! ([`crate::containers::lock_container`]) from before it reads anything: a new card, a
//! template made a card ([`adds_card`]), a copy, an import, the next card of one that
//! repeats, and cards that come back from the trash. Templates and cards in the trash
//! are not counted. A write of many blocks reads a board's cards once ([`CardRooms`]),
//! and counts the cards it adds itself.
//!
//! A card's place (`order`) is the server's: a new card that comes without one goes
//! last, after the greatest order of the board; a change of a card keeps the place it
//! has ([`keep_stored_order`]), which only the operations that move cards change.

use std::collections::HashMap;

use fvoci_model::{
    Block, BlockError, BlockType, CARDS_PER_BOARD, PAGE_ORDER_FIELD, PlacedCard, TEMPLATE_FIELD,
    card_order_of, is_order, order_between, sort_placed,
};
use serde_json::Value;

use crate::db::{Dialect, Id, Scope, Sql};
use crate::error::StoreError;

/// Whether the write of `block`, stored before as `stored` (`None` for a new block),
/// adds an ordinary card to its board: a new card that is no template, or a template
/// made a card.
pub(crate) fn adds_card(block: &Block, stored: Option<&Block>) -> bool {
    block.takes_number() && stored.is_none_or(Block::is_template)
}

/// Gives a card that is changed the place it is stored with, whatever the write sent:
/// the order is the server's, which moves cards by their own operations.
pub(crate) fn keep_stored_order(block: &mut Block, stored: &Block) {
    if block.block_type != BlockType::Card {
        return;
    }
    match stored.fields.get(PAGE_ORDER_FIELD) {
        Some(order) => block
            .fields
            .insert(PAGE_ORDER_FIELD.to_owned(), order.clone()),
        None => block.fields.remove(PAGE_ORDER_FIELD),
    };
}

/// The error of a board that has no room for more cards.
fn too_many(block_id: &str) -> StoreError {
    StoreError::InvalidBlock {
        id: block_id.to_owned(),
        source: BlockError::TooManyCards {
            limit: CARDS_PER_BOARD,
        },
    }
}

/// The room of one board, as a write found it and has taken of it since.
#[derive(Debug, Clone)]
struct Room {
    /// Its ordinary cards, with those the write added.
    count: u64,
    /// The greatest order among them.
    last: Option<String>,
}

/// The room of the boards one write adds cards to, read once a board.
#[derive(Debug, Default)]
pub(crate) struct CardRooms {
    rooms: HashMap<String, Room>,
}

impl CardRooms {
    /// Takes room on its board for `block`, a card the write adds ([`adds_card`]), and
    /// places it last where it comes without a place. Its board is held.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidBlock`] with [`BlockError::TooManyCards`] if the
    /// board has [`CARDS_PER_BOARD`] cards, and the store's error.
    pub(crate) async fn take(
        &mut self,
        scope: &mut Scope<'_>,
        block: &mut Block,
    ) -> Result<(), StoreError> {
        if !self.rooms.contains_key(&block.container_id) {
            let room = read_room(scope, &block.container_id).await?;
            self.rooms.insert(block.container_id.clone(), room);
        }
        let Some(room) = self.rooms.get_mut(&block.container_id) else {
            return Ok(());
        };
        if room.count >= u64::from(CARDS_PER_BOARD) {
            return Err(too_many(&block.id));
        }
        room.count += 1;
        if let Some(order) = card_order_of(&block.fields) {
            if room.last.as_deref().is_none_or(|last| order > last) {
                room.last = Some(order.to_owned());
            }
        } else if let Ok(order) = order_between(room.last.as_deref(), None) {
            block
                .fields
                .insert(PAGE_ORDER_FIELD.to_owned(), Value::from(order.as_str()));
            room.last = Some(order);
        }
        Ok(())
    }
}

/// Refuses `adding` ordinary cards that come back to `board_id` from the trash where
/// the board has no room for them. Its board is held.
///
/// # Errors
///
/// Returns [`StoreError::InvalidBlock`] with [`BlockError::TooManyCards`] naming
/// `block_id`, and the store's error.
pub(crate) async fn check_room(
    scope: &mut Scope<'_>,
    board_id: &str,
    adding: usize,
    block_id: &str,
) -> Result<(), StoreError> {
    if adding == 0 {
        return Ok(());
    }
    let adding = u64::try_from(adding).unwrap_or(u64::MAX);
    let most = u64::from(CARDS_PER_BOARD);
    // Every card that is no template has a number; a template may keep the one it had.
    // That count is read from the index alone, and is never less than the cards.
    let mut sql = scope.sql("SELECT COUNT(*) FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id)).push(" AND number IS NOT NULL");
    let numbered: i64 = scope.one(sql, "count").await?;
    if u64::try_from(numbered).unwrap_or(0).saturating_add(adding) <= most {
        return Ok(());
    }
    let room = read_room(scope, board_id).await?;
    if room.count.saturating_add(adding) > most {
        return Err(too_many(block_id));
    }
    Ok(())
}

/// The ordinary cards of a board, `count`, and the greatest of their orders, `last`.
async fn read_room(scope: &mut Scope<'_>, board_id: &str) -> Result<Room, StoreError> {
    let order = scope.json_text("fields", PAGE_ORDER_FIELD);
    let mut sql = scope.sql("SELECT COUNT(*), MAX(");
    sql.push(&order);
    if scope.dialect() == Dialect::Postgres {
        // The greatest by byte, as orders compare.
        sql.push(" COLLATE \"C\"");
    }
    sql.push(") FROM blocks WHERE ");
    push_ordinary_cards_of(scope, &mut sql, board_id);
    let row = scope.fetch_optional(sql).await?.ok_or(StoreError::NoRows)?;
    let count = u64::try_from(row.int(0)?).unwrap_or(0);
    let mut last = row.opt_text(1)?;
    if last.as_deref().is_some_and(|last| !is_order(last)) {
        // A value that is no order is no place: the greatest of those that are.
        last = board_places(scope, board_id)
            .await?
            .into_iter()
            .filter_map(|card| card.order)
            .max();
    }
    Ok(Room { count, last })
}

/// Appends the condition of the ordinary cards of `board_id`: of the board, cards, and
/// no templates.
fn push_ordinary_cards_of(scope: &Scope<'_>, sql: &mut Sql, board_id: &str) {
    sql.push_bind("container_id = ", Id(board_id))
        .push_bind(" AND type = ", BlockType::Card.as_str())
        .push(" AND ")
        .push(&scope.json_is_not_true("fields", TEMPLATE_FIELD));
}

/// The ordinary cards of a board in its manual order ([`sort_placed`]): their places,
/// where they are orders, and when they were made.
pub(crate) async fn board_places(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<PlacedCard>, StoreError> {
    let order = scope.json_text("fields", PAGE_ORDER_FIELD);
    let mut sql = scope.sql("SELECT id, ");
    sql.push(&order).push(", created_at FROM blocks WHERE ");
    push_ordinary_cards_of(scope, &mut sql, board_id);
    let mut cards = Vec::new();
    for row in scope.fetch_all(sql).await? {
        cards.push(PlacedCard {
            id: row.id(0)?,
            order: row.opt_text(1)?.filter(|order| is_order(order)),
            created_at: row.int(2)?,
        });
    }
    sort_placed(&mut cards);
    Ok(cards)
}

/// Stores the places of cards (`fields.order`), by identifier, and nothing else of
/// them: who changed them last stays, and their `updatedAt` moves on so that whoever
/// holds them takes the change. An empty order takes the place away.
pub(crate) async fn write_orders(
    scope: &mut Scope<'_>,
    orders: &[(String, String)],
) -> Result<(), StoreError> {
    for (card_id, order) in orders {
        let mut sql = if order.is_empty() {
            unplace(scope)
        } else {
            crate::pages::set_order(scope, order.clone())
        };
        sql.push_bind(" WHERE id = ", Id(card_id))
            .push_bind(" AND type = ", BlockType::Card.as_str());
        scope.execute(sql).await?;
    }
    Ok(())
}

/// The start of the statement that takes the place of cards away, as
/// [`crate::pages::set_order`] gives one.
fn unplace(scope: &Scope<'_>) -> Sql {
    let mut sql = scope.sql("UPDATE blocks SET fields = ");
    match scope.dialect() {
        Dialect::Sqlite => sql.push("json_remove(fields, '$.order')"),
        Dialect::Postgres => sql.push("(fields::jsonb - 'order')::json"),
    };
    sql.push(", updated_at = ")
        .push(&scope.greatest_open())
        .bind(scope.now_millis())
        .push(", updated_at + 1)");
    sql
}
