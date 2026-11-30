//! Cards of a board set back as they were, all at once (`revertCards`): what an undo of
//! a change of several cards sends, as one write in place of one request a card.

use std::collections::HashMap;

use fvoci_model::{Block, BlockType, CardRevertBatch, RECURRED_TO_FIELD, RevertedCards};
use serde_json::Value;

use super::blocks::{ChangeAction, log_notification};
use super::changes::Changes;
use super::{App, ChangeNotification, Reached};
use crate::collab::Deletion;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// What who may not edit the board is refused setting cards back with.
pub const REVERT_CARDS_DENIED: &str = "access denied to revert cards";

impl App {
    /// Sets the cards of `batch` on the board `on` reached back, for its editors, all or
    /// none in one transaction under the board's lock (`Store::revert_cards`): the
    /// `Collab` gate is held first, and where the batch takes back next cards, the
    /// documents of those are written and let go before they go to the trash. The cards
    /// set back are told as changed and the next cards taken back as deleted.
    ///
    /// # Errors
    ///
    /// Returns [`REVERT_CARDS_DENIED`] as [`Reached::require`] does, and what the store
    /// refuses: a card that is no live card of the board nor in its trash, a template, a
    /// next card the card does not name, or a value that is refused (400).
    pub async fn revert_cards(
        &self,
        on: &Reached,
        batch: &CardRevertBatch,
        notification: ChangeNotification,
    ) -> Result<RevertedCards, AppError> {
        let container = on.require(ContainerPermission::ManageCards, REVERT_CARDS_DENIED)?;
        let (board_id, user_id) = (on.container_id(), on.user_id());
        let next_ids = self.next_cards_taken_back(board_id, batch).await?;
        let reverted = if next_ids.is_empty() {
            let _structure = self.collab().changing_structure(self, board_id).await;
            self.store_telling(notification)
                .revert_cards(board_id, batch, user_id)
                .await?
        } else {
            let (owned_board, owned_batch, owned_user) =
                (board_id.to_owned(), batch.clone(), user_id.to_owned());
            // The store finds, under the board's lock, which next cards still go: one
            // completed since stays, and so does its room.
            self.collab()
                .remove_some(
                    self,
                    Deletion::Blocks {
                        container_id: board_id.to_owned(),
                        block_ids: next_ids,
                    },
                    async move |app| {
                        Ok(app
                            .store_telling(notification)
                            .revert_cards(&owned_board, &owned_batch, &owned_user)
                            .await?)
                    },
                    |reverted| {
                        reverted
                            .deleted
                            .iter()
                            .map(|block| block.id.as_str())
                            .collect()
                    },
                )
                .await?
        };
        let cards = self
            .cards_of_blocks(&reverted.cards.iter().collect::<Vec<_>>())
            .await?;
        for block in &reverted.cards {
            log_notification(notification, ChangeAction::Update, &block.id);
        }
        for next_id in &reverted.deleted_next_ids {
            log_notification(notification, ChangeAction::Delete, next_id);
        }
        let deleted_cards: Vec<Block> = reverted
            .deleted
            .into_iter()
            .filter(|block| block.block_type == BlockType::Card)
            .collect();
        self.tell(
            Changes::in_workspace(&container.workspace_id)
                .changed(reverted.cards)
                .deleted(deleted_cards),
        );
        Ok(RevertedCards {
            cards,
            deleted_next_ids: reverted.deleted_next_ids,
        })
    }

    /// The next cards `batch` would take back as the board is now: each one a card of
    /// the batch names as the one it made (`recurredTo`), a live card of the board that
    /// is no template and has made none of its own. Only their documents are written
    /// before the store's transaction, and only those of them the store did delete are
    /// let go after it; one that stays (the store, under the board's lock, finds
    /// otherwise) keeps its editors.
    async fn next_cards_taken_back(
        &self,
        board_id: &str,
        batch: &CardRevertBatch,
    ) -> Result<Vec<String>, AppError> {
        let named: Vec<(&str, &str)> = batch
            .cards
            .iter()
            .filter_map(|item| {
                let take = item.take_back_next.as_ref()?;
                Some((item.card_id.as_str(), take.next_id.as_str()))
            })
            .collect();
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = named
            .iter()
            .flat_map(|(card, next)| [(*card).to_owned(), (*next).to_owned()])
            .collect();
        let found: HashMap<String, Block> = self
            .store()
            .get_blocks_by_ids(&ids)
            .await?
            .into_iter()
            .filter(|block| block.container_id == board_id && block.block_type == BlockType::Card)
            .map(|block| (block.id.clone(), block))
            .collect();
        Ok(named
            .into_iter()
            .filter(|(card, next)| {
                let names_it = found.get(*card).is_some_and(|card| {
                    card.fields.get(RECURRED_TO_FIELD).and_then(Value::as_str) == Some(*next)
                });
                let goes = found.get(*next).is_some_and(|next| {
                    !next.is_template() && !next.fields.contains_key(RECURRED_TO_FIELD)
                });
                names_it && goes
            })
            .map(|(_, next)| next.to_owned())
            .collect())
    }
}
