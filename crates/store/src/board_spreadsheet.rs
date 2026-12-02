//! The cards of a spreadsheet's rows added to a board that is there: in one transaction
//! the board is held, its properties as they are then decide what the rows make
//! ([`fvoci_model::plan_cards`]), the properties and options the rows add are stored
//! with it, and the cards after its last.

use fvoci_model::{
    Block, Container, ContainerKind, NewOptions, SpreadsheetCards, SpreadsheetPlanError,
    SpreadsheetWarnings, plan_cards,
};

use crate::Store;
use crate::blocks::insert_blocks;
use crate::card_room;
use crate::containers;
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;

/// What adding a spreadsheet's cards to a board stored.
#[derive(Debug, Clone, PartialEq)]
pub struct SpreadsheetAppend {
    /// The board as it is stored after: with the properties and options the rows added.
    pub board: Container,
    /// Whether the board's properties changed.
    pub properties_changed: bool,
    /// The properties the rows added.
    pub added_property_ids: Vec<String>,
    /// The cards, in the order of the rows, as they are stored.
    pub cards: Vec<Block>,
    /// The other cards of the board the write numbered anew.
    pub renumbered: Vec<Block>,
    /// What the rows came to besides their cards.
    pub warnings: SpreadsheetWarnings,
}

impl Store {
    /// Adds the cards of `cards` to the board `board_id`, as the module says: what the
    /// rows name of properties and options the board lacks is added to it first, where
    /// `new_options` says whether a property gets options, and each card goes after the board's
    /// last. Nothing is stored when the rows make no cards.
    ///
    /// # Errors
    ///
    /// Returns a not-found error for a board that is not there, deleted, or not a board
    /// of cards, the errors of storing the board and its cards, and, as the inner error
    /// with nothing stored, why the rows make no cards on the board as it is.
    pub async fn append_spreadsheet_cards(
        &self,
        board_id: &str,
        cards: SpreadsheetCards,
        new_options: NewOptions,
        user_id: &str,
    ) -> Result<Result<SpreadsheetAppend, SpreadsheetPlanError>, StoreError> {
        self.transaction(async |scope| {
            containers::hold_container(scope, board_id).await?;
            let mut board = containers::get_container(scope, board_id).await?;
            if board.kind != ContainerKind::Board || board.deleted_at.is_some() {
                return Err(StoreError::not_found("boards"));
            }
            let plan = match plan_cards(board_id, &board.card_properties, cards, new_options) {
                Ok(plan) => plan,
                Err(refused) => return Ok(Err(refused)),
            };
            if plan.cards.is_empty() {
                // Rows that make no cards change nothing: not the properties they name either.
                return Ok(Ok(SpreadsheetAppend {
                    board,
                    properties_changed: false,
                    added_property_ids: Vec::new(),
                    cards: Vec::new(),
                    renumbered: Vec::new(),
                    warnings: plan.warnings,
                }));
            }
            let properties_changed = plan.card_properties != board.card_properties;
            if properties_changed {
                board.card_properties = plan.card_properties;
                containers::insert_container(scope, &mut board, user_id).await?;
            }
            let mut made = plan.cards;
            let telling = Telling::of(scope);
            insert_blocks(scope, &mut made, user_id, NewBodyFiles::Recorded, telling).await?;
            let renumbered =
                card_room::take_renumbered(scope, made.iter().map(|card| card.id.as_str())).await?;
            Ok(Ok(SpreadsheetAppend {
                board,
                properties_changed,
                added_property_ids: plan.added_property_ids,
                cards: made,
                renumbered,
                warnings: plan.warnings,
            }))
        })
        .await
    }
}
