//! Inserting, patching and deleting blocks, and whom each write tells.

use fvoci_model::{Block, BlockPatch, BlockPatchBatch, BlockType};
use fvoci_store::ByAgent;

use super::super::App;
use super::super::changes::Changes;
use super::{ChangeAction, ChangeNotification, LOG_TARGET, log_notification};
use crate::collab::Deletion;
use crate::error::AppError;

impl App {
    /// Inserts a block, or updates the block that already has its identifier, and tells
    /// websocket listeners and webhooks in the background.
    ///
    /// `block` is updated as [`fvoci_store::Store::insert_block`] describes.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the block's board does not exist and
    /// a bad request if the title or the fields are too large.
    pub(in crate::app) async fn insert_block(
        &self,
        block: &mut Block,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        let container = self.store().get_container(&block.container_id).await?;
        // A card stored again writes its body whole, around its document.
        let whole_body_cards = if block.block_type.has_room() {
            vec![(block.id.clone(), block.container_id.clone())]
        } else {
            Vec::new()
        };
        let (mut stored, modified_by) = (block.clone(), modified_by.to_owned());
        let renumbered;
        (*block, renumbered) = self
            .write_blocks(
                vec![block.container_id.clone()],
                whole_body_cards,
                async move |app| {
                    let renumbered = app
                        .store_telling(notification)
                        .insert_block_renumbering(&mut stored, &modified_by)
                        .await?;
                    Ok((stored, renumbered))
                },
            )
            .await?;
        log_notification(notification, ChangeAction::Add, &block.id);
        self.tell(
            Changes::in_workspace(&container.workspace_id)
                .changed([block.clone()])
                .changed(renumbered),
        );
        Ok(())
    }

    /// Inserts several blocks of one board as [`App::insert_block`] does, telling
    /// websocket listeners about each right after it is stored and webhooks in the
    /// background. No blocks are no error.
    ///
    /// The blocks are stored atomically (all or none).
    ///
    /// # Errors
    ///
    /// Returns a bad request if the blocks belong to more than one board or a title or
    /// the fields of a block are too large, and a not-found error if the board does not
    /// exist.
    pub(in crate::app) async fn insert_blocks(
        &self,
        blocks: &mut [Block],
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        let Some(first) = blocks.first() else {
            return Ok(());
        };
        let container_id = first.container_id.clone();
        if blocks
            .iter()
            .any(|block| block.container_id != container_id)
        {
            return Err(AppError::bad_request(
                "the blocks belong to more than one board",
            ));
        }
        let container = self.store().get_container(&container_id).await?;

        // Store all blocks atomically so a failure leaves none persisted. Cards stored
        // again write their bodies whole, around their documents.
        let cards: Vec<(String, String)> = blocks
            .iter()
            .filter(|block| block.block_type.has_room())
            .map(|block| (block.id.clone(), container_id.clone()))
            .collect();
        let (mut stored, modified_by) = (blocks.to_vec(), modified_by.to_owned());
        let (stored, renumbered) = self
            .write_blocks(vec![container_id], cards, async move |app| {
                let renumbered = app
                    .store_telling(notification)
                    .insert_blocks_renumbering(&mut stored, &modified_by)
                    .await?;
                Ok((stored, renumbered))
            })
            .await?;
        blocks.clone_from_slice(&stored);
        // Told before the answer: the client of the write has heard of every block then,
        // and of the other cards of the board numbered anew to make room.
        self.tell_now(
            Changes::in_workspace(&container.workspace_id)
                .changed(stored)
                .changed(renumbered),
        )
        .await;
        for block in blocks.iter() {
            log_notification(notification, ChangeAction::Add, &block.id);
        }
        Ok(())
    }

    /// Applies a patch to a block and returns the patched block; websocket listeners
    /// and webhooks are told in the background.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the block or its board does not exist and
    /// a bad request if the patched title or fields are too large.
    pub(in crate::app) async fn patch_block(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<Block, AppError> {
        self.patch_block_as(block_id, patch, modified_by, notification, None)
            .await
    }

    /// As [`App::patch_block`], by `modified_by` themselves, or by an agent through a
    /// personal API token of theirs (`agent`). An agent's body written whole is refused
    /// while people may write in it, as it would lose what they typed and have not
    /// sent, and is kept as the agent's version after the body before.
    ///
    /// # Errors
    ///
    /// As [`App::patch_block`], and 409 `room_has_active_editors` for an agent.
    pub(in crate::app) async fn patch_block_as(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        modified_by: &str,
        notification: ChangeNotification,
        agent: Option<ByAgent<'_>>,
    ) -> Result<Block, AppError> {
        let old_block = self.store().get_block(block_id).await?;
        let container = self.store().get_container(&old_block.container_id).await?;
        self.patch_loaded_block_as(
            old_block,
            &container.workspace_id,
            patch,
            modified_by,
            notification,
            agent,
        )
        .await
    }

    /// `patch`, which sets no body, with its `readAt` moved past what was written of the
    /// body of `read` alone since it was read: what its editors typed, written to the card
    /// before a write around its document. Such a patch holds nothing of the body, and is
    /// refused only where something else of the card changed since its writer read it
    /// (another completion that advanced it, a value, its title): the store checks the
    /// `readAt` against the card as it is then, under the board's lock.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the card is gone.
    pub(in crate::app) async fn read_past_body_writes(
        &self,
        read: &Block,
        mut patch: BlockPatch,
    ) -> Result<BlockPatch, AppError> {
        if !patch.body.is_keep() || patch.read_at != Some(read.updated_at) {
            return Ok(patch);
        }
        let now = self.store().get_block(&read.id).await?;
        let body_alone = (&now.title, &now.parent_id, &now.fields, &now.container_id)
            == (
                &read.title,
                &read.parent_id,
                &read.fields,
                &read.container_id,
            );
        if body_alone {
            patch.read_at = Some(now.updated_at);
        }
        Ok(patch)
    }

    /// `batch` with the `readAt` of each patch of a block of `read` moved past what was
    /// written of its body alone since it was read ([`App::read_past_body_writes`]).
    ///
    /// # Errors
    ///
    /// Returns a not-found error if one of the blocks is gone.
    async fn read_batch_past_body_writes(
        &self,
        read: &[Block],
        mut batch: BlockPatchBatch,
    ) -> Result<BlockPatchBatch, AppError> {
        for (block_id, patch) in batch.block_ids.iter().zip(&mut batch.block_patches) {
            if let Some(block) = read.iter().find(|block| block.id == *block_id) {
                *patch = self
                    .read_past_body_writes(block, std::mem::take(patch))
                    .await?;
            }
        }
        Ok(batch)
    }

    /// Applies each patch of a batch to the block at the same position, all or none;
    /// websocket listeners in `workspace_id` and webhooks are told in the background.
    ///
    /// The blocks may belong to different boards. The members of each block's board who
    /// listen to `workspace_id` are told, so a workspace other than the boards' own reaches only
    /// the listeners of the blocks themselves.
    ///
    /// # Errors
    ///
    /// Returns a not-found error unless every identifier names exactly one block
    /// (an identifier listed twice counts as missing), a bad request if a
    /// patched title or the patched fields are too large, and an internal error if
    /// there are fewer patches than identifiers.
    pub(in crate::app) async fn patch_blocks(
        &self,
        workspace_id: &str,
        batch: &BlockPatchBatch,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        // Verify that every referenced block exists before writing patches.
        let blocks = self.store().get_blocks_by_ids(&batch.block_ids).await?;
        // Whole bodies are written around the documents of bodies edited together.
        let card_ids =
            crate::collab::cards_written_whole(&blocks, &batch.block_ids, &batch.block_patches);
        let containers: Vec<String> = blocks
            .iter()
            .map(|block| block.container_id.clone())
            .collect();
        // As they were read, the blocks written around their documents.
        let read: Vec<Block> = blocks
            .iter()
            .filter(|block| card_ids.iter().any(|(card_id, _)| *card_id == block.id))
            .cloned()
            .collect();
        let (owned_batch, modified_by) = (batch.clone(), modified_by.to_owned());
        let renumbered = self
            .write_blocks(containers, card_ids, async move |app| {
                let batch = app.read_batch_past_body_writes(&read, owned_batch).await?;
                Ok(app
                    .store_telling(notification)
                    .patch_blocks_renumbering(&batch, &modified_by)
                    .await?)
            })
            .await?;
        for block_id in &batch.block_ids {
            log_notification(notification, ChangeAction::Update, block_id);
        }
        // Read again as they are told: one deleted meanwhile is not told of. The other
        // cards numbered anew to make room for a card a patch added are told as stored.
        let told = Changes::in_workspace(workspace_id)
            .reread(batch.block_ids.clone())
            .changed(renumbered);
        self.tell_with_next_cards(workspace_id, told, blocks);
        Ok(())
    }

    /// Tells of `told` in the background and then, where cards of `before` repeat, of
    /// the next cards that completing them made: after the cards they follow, read as
    /// they are told.
    fn tell_with_next_cards(&self, workspace_id: &str, told: Changes, before: Vec<Block>) {
        let repeating: Vec<String> = before
            .iter()
            .filter(|block| block.fields.contains_key(fvoci_model::RECURRENCE_FIELD))
            .map(|block| block.id.clone())
            .collect();
        if repeating.is_empty() {
            self.tell(told);
            return;
        }
        let (app, workspace_id) = (self.clone(), workspace_id.to_owned());
        self.spawn_background(async move {
            app.tell_now(told).await;
            let mut after = Vec::with_capacity(repeating.len());
            for block_id in &repeating {
                match app.store().get_block(block_id).await {
                    Ok(block) => after.push(block),
                    // Deleted meanwhile: its next card, if it made one, is not told of.
                    Err(error) if error.is_not_found() => {}
                    Err(error) => {
                        tracing::error!(target: LOG_TARGET, %error, block_id, "cannot read a completed card to tell of its next");
                        return;
                    }
                }
            }
            let made = cards_made_after(&before, &after);
            app.tell_now(Changes::in_workspace(&workspace_id).reread(made))
                .await;
        });
    }

    /// Deletes a block and everything below it; websocket listeners are told in the
    /// background. Webhooks are not told about deletions.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the block or its board does not exist.
    pub(in crate::app) async fn delete_block(
        &self,
        block_id: &str,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        let block = self.store().get_block(block_id).await?;
        let container = self.store().get_container(&block.container_id).await?;
        let (removed, by) = (block_id.to_owned(), modified_by.to_owned());
        let deleted = self
            .collab()
            .remove(self, Deletion::Block(removed.clone()), async move |app| {
                Ok(app.store().delete_block_family(&removed, &by).await?)
            })
            .await?;
        log_notification(notification, ChangeAction::Delete, block_id);
        // The deleted block, and the cards below a card that went to the trash with it,
        // so that a board's clients drop the cards below it too.
        let child_cards: Vec<Block> = deleted
            .into_iter()
            .filter(|each| each.id != block.id && each.block_type == BlockType::Card)
            .collect();
        let told = std::iter::once(block).chain(child_cards);
        self.tell(Changes::in_workspace(&container.workspace_id).deleted(told));
        Ok(())
    }
}

/// The raw writes of blocks, which ask nobody whether they may: for the fixtures of the
/// integration tests, which set the scene a request then meets. A route writes a block
/// through what it reached ([`super::super::Reached`]), never through these.
#[cfg(feature = "test-util")]
impl App {
    /// `App::insert_block`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::insert_block` returns.
    #[doc(hidden)]
    pub async fn insert_block_unchecked(
        &self,
        block: &mut Block,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        self.insert_block(block, modified_by, notification).await
    }

    /// `App::insert_blocks`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::insert_blocks` returns.
    #[doc(hidden)]
    pub async fn insert_blocks_unchecked(
        &self,
        blocks: &mut [Block],
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        self.insert_blocks(blocks, modified_by, notification).await
    }

    /// `App::patch_block`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::patch_block` returns.
    #[doc(hidden)]
    pub async fn patch_block_unchecked(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<Block, AppError> {
        self.patch_block(block_id, patch, modified_by, notification)
            .await
    }

    /// `App::patch_blocks`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::patch_blocks` returns.
    #[doc(hidden)]
    pub async fn patch_blocks_unchecked(
        &self,
        workspace_id: &str,
        batch: &BlockPatchBatch,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        self.patch_blocks(workspace_id, batch, modified_by, notification)
            .await
    }

    /// `App::delete_block`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::delete_block` returns.
    #[doc(hidden)]
    pub async fn delete_block_unchecked(
        &self,
        block_id: &str,
        modified_by: &str,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        self.delete_block(block_id, modified_by, notification).await
    }

    /// `App::undelete_block`, which only the logic layer calls otherwise.
    ///
    /// # Errors
    ///
    /// What `App::undelete_block` returns.
    #[doc(hidden)]
    pub async fn undelete_block_unchecked(
        &self,
        block_id: &str,
        modified_by: &str,
    ) -> Result<Block, AppError> {
        self.undelete_block(block_id, modified_by).await
    }
}

/// The cards of `renumbered` but those of `told`, which are told of already.
pub(super) fn besides(mut renumbered: Vec<Block>, told: &[String]) -> Vec<Block> {
    renumbered.retain(|card| !told.contains(&card.id));
    renumbered
}

/// The cards that changes made after the cards they completed: of each card of `after`
/// that is of `before` too, the next card it names (`recurredTo`) where it named
/// another, or none, before.
pub(in crate::app) fn cards_made_after(before: &[Block], after: &[Block]) -> Vec<String> {
    let next_of = |block: &Block| {
        block
            .fields
            .get_str(fvoci_model::RECURRED_TO_FIELD)
            .map(str::to_owned)
    };
    after
        .iter()
        .filter_map(|card| {
            let next = next_of(card)?;
            let was = before.iter().find(|old| old.id == card.id)?;
            (next_of(was).as_deref() != Some(next.as_str())).then_some(next)
        })
        .collect()
}
