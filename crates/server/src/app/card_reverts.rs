//! Cards of a board set back as they were, all at once (`revertCards`): what an undo of
//! a change of several cards sends, as one write in place of one request a card.

use fvoci_model::{Block, BlockType, CardRevertBatch, RevertedCards};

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
    /// set back are told as changed, the next cards taken back as deleted, and the other
    /// cards numbered anew to make room as changed too.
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
                .deleted(deleted_cards)
                .changed(reverted.renumbered),
        );
        Ok(RevertedCards {
            cards,
            deleted_next_ids: reverted.deleted_next_ids,
        })
    }

    /// The next cards `batch` may take back, as the board is now: each one it names
    /// (`takeBackNext.nextId`) that is a card of the board. Their documents are written
    /// before the store's transaction, which finds under the board's lock which of them
    /// do go; only those are let go after it, and one that stays keeps its editors. One
    /// that is gone already is the store's to pass over, which gives its card the
    /// recurrence back.
    async fn next_cards_taken_back(
        &self,
        board_id: &str,
        batch: &CardRevertBatch,
    ) -> Result<Vec<String>, AppError> {
        let mut next_ids: Vec<String> = batch
            .cards
            .iter()
            .filter_map(|item| Some(item.take_back_next.as_ref()?.next_id.clone()))
            .collect();
        if next_ids.is_empty() {
            return Ok(Vec::new());
        }
        next_ids.sort_unstable();
        next_ids.dedup();
        Ok(self
            .store()
            .get_blocks_on_board(board_id, &next_ids)
            .await?
            .into_iter()
            .filter(|block| block.block_type == BlockType::Card)
            .map(|block| block.id)
            .collect())
    }
}
