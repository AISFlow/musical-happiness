//! Operations on many cards of a board at once: deleted, patched and restored together.

use fvoci_model::{Block, BlockPatchBatch, BlockType, Card, CardBatchPatch, RestoredCards};

use super::super::blocks::{ChangeAction, log_notification};
use super::super::changes::Changes;
use super::super::{App, ChangeNotification, Reached};
use super::{DELETE_CARDS_DENIED, PATCH_CARDS_DENIED, RESTORE_CARDS_DENIED};
use crate::collab::Deletion;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl App {
    /// Atomically deletes `1..=200` cards on the board `on` reached, for its editors, as
    /// individually restorable deletion families, acquiring the `Collab` container gate
    /// before the database lock. Only the documents of the board's own cards are written
    /// before it (`Deletion::Blocks`).
    ///
    /// # Errors
    ///
    /// Returns [`DELETE_CARDS_DENIED`] as [`Reached::require`] does, 400 for
    /// invalid/duplicate `card_ids` or non-card blocks, and 404 if any requested card is
    /// not on the board.
    pub async fn batch_delete_cards(
        &self,
        on: &Reached,
        card_ids: &[String],
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        let container = on.require(ContainerPermission::ManageCards, DELETE_CARDS_DENIED)?;
        let (board_id, user_id) = (on.container_id(), on.user_id());
        let owned_board = board_id.to_owned();
        let owned_ids = card_ids.to_vec();
        let owned_user = user_id.to_owned();
        let deleted = self
            .collab()
            .remove(
                self,
                Deletion::Blocks {
                    container_id: board_id.to_owned(),
                    block_ids: card_ids.to_vec(),
                },
                async move |app| {
                    Ok(app
                        .store_telling(notification)
                        .batch_delete_cards(&owned_board, &owned_ids, &owned_user)
                        .await?)
                },
            )
            .await?;
        for card_id in card_ids {
            log_notification(notification, ChangeAction::Delete, card_id);
        }
        let deleted_cards = deleted
            .into_iter()
            .filter(|block| block.block_type == BlockType::Card);
        self.tell(Changes::in_workspace(&container.workspace_id).deleted(deleted_cards));
        Ok(())
    }

    /// Changes the property values of the cards of `batch` on the board `on` reached alike,
    /// all or none in one transaction, broadcasting updates in the background.
    ///
    /// # Errors
    ///
    /// Returns [`PATCH_CARDS_DENIED`], 404 for a card not on the board, 400 for a template,
    /// or the errors of `App::patch_blocks`.
    pub async fn patch_cards(
        &self,
        on: &Reached,
        batch: &CardBatchPatch,
        notification: ChangeNotification,
    ) -> Result<Vec<Card>, AppError> {
        let container = on.require(ContainerPermission::ManageCards, PATCH_CARDS_DENIED)?;
        let (board_id, user_id) = (on.container_id(), on.user_id());
        self.check_batch_relation_permissions(user_id, container, batch)
            .await?;
        let cards = self.cards_of_board(board_id, &batch.card_ids).await?;
        if let Some(index) = cards.iter().position(Block::is_template) {
            return Err(AppError::bad_request(
                "a template of the board's cards is not patched in a batch",
            )
            .with_pointer(format!("/cardIds/{index}")));
        }
        let block_patches = batch
            .card_ids
            .iter()
            .map(|id| batch.card_patch(id).to_block_patch())
            .collect::<Result<Vec<_>, _>>()?;
        let alike = BlockPatchBatch {
            block_ids: batch.card_ids.clone(),
            block_patches,
        };
        self.patch_blocks(&container.workspace_id, &alike, user_id, notification)
            .await?;
        let blocks = self.cards_of_board(board_id, &batch.card_ids).await?;
        self.cards_of_blocks(&blocks.iter().collect::<Vec<_>>())
            .await
    }

    /// Atomically restores `1..=200` deleted cards on the board `on` reached, for its
    /// editors, acquiring the `Collab` structure lock before the database lock and
    /// returning the restored cards.
    ///
    /// # Errors
    ///
    /// Returns [`RESTORE_CARDS_DENIED`] as [`Reached::require`] does, 400 for
    /// invalid/duplicate `card_ids`, 404 if any requested card is not in the board's
    /// trash, and 409 if a card cannot be restored.
    pub async fn batch_restore_cards(
        &self,
        on: &Reached,
        card_ids: &[String],
    ) -> Result<RestoredCards, AppError> {
        let container = on.require(ContainerPermission::ManageCards, RESTORE_CARDS_DENIED)?;
        let (board_id, user_id) = (on.container_id(), on.user_id());
        let restored = {
            let _structure = self.collab().changing_structure(self, board_id).await;
            self.store()
                .batch_restore_cards(board_id, card_ids, user_id)
                .await?
        };
        let restored_cards: Vec<&Block> = restored
            .iter()
            .filter(|block| block.block_type == BlockType::Card)
            .collect();
        let cards = self.cards_of_blocks(&restored_cards).await?;
        for block in &restored_cards {
            log_notification(ChangeNotification::Send, ChangeAction::Add, &block.id);
        }

        let restored_cards = restored
            .into_iter()
            .filter(|block| block.block_type == BlockType::Card);
        self.tell(Changes::in_workspace(&container.workspace_id).changed(restored_cards));
        Ok(RestoredCards { cards })
    }
}
