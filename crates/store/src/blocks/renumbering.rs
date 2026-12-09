//! Writes of blocks that answer with the other cards of their boards they numbered anew:
//! a card that goes last where the place after the board's last would be too long gives
//! every card of the board a place anew first ([`crate::card_room`]), and whoever holds
//! those cards is told of them.
//!
//! A card's two-way relation values are synced on the boards they are paired with in the
//! same transaction: a link added or removed on one side is added or removed on the other
//! ([`crate::relation_sync`]). The write holds every board it spans first, in the order
//! of their identifiers; one that finds a board paired while it waited tries again, having
//! written nothing, with that board held too.

use std::collections::{BTreeSet, HashMap};

use fvoci_model::{Block, BlockPatch, BlockPatchBatch, BlockType, ContainersAndBlocksError};

use super::{
    BodyWrite, NewBodyFiles, StoreError, Telling, card_room, card_values, find_block,
    find_container_id, find_container_ids, insert_block, insert_blocks, patch_block,
    patch_block_naming,
};
use crate::Store;
use crate::board_automations::settle_written;
use crate::body_versions::ByAgent;
use crate::relation_sync::{self, MAX_LOCK_ATTEMPTS, SyncAttempt};
use crate::webhook_outbox;

impl Store {
    /// Inserts or updates `block` as [`Store::insert_block`] does, and returns the other
    /// cards of its board the write numbered anew, as
    /// [`Store::insert_blocks_renumbering`] does, with the cards its automations and its
    /// two-way relations changed.
    ///
    /// # Errors
    ///
    /// As [`Store::insert_block`], and [`StoreError::PairingsChanged`] if its board was
    /// paired with another while it waited for it, on every attempt.
    pub async fn insert_block_renumbering(
        &self,
        block: &mut Block,
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let mut candidate = block.clone();
            let attempt = self
                .transaction(async |scope| {
                    let boards = [candidate.container_id.as_str()];
                    let locked =
                        match relation_sync::lock_with_paired_boards(scope, &boards, &extra).await?
                        {
                            SyncAttempt::Done(locked) => locked,
                            SyncAttempt::RetryWith(more) => {
                                return Ok(SyncAttempt::RetryWith(more));
                            }
                        };
                    let before = find_block(scope, &candidate.id).await?;
                    insert_block(scope, &mut candidate, user_id).await?;
                    let written =
                        relation_sync::with_next_cards(scope, vec![(before, candidate.clone())])
                            .await?;
                    let synced =
                        relation_sync::sync_cards_after_write(scope, &written, &locked, user_id)
                            .await?;
                    let mut changed =
                        settle_written(scope, std::slice::from_mut(&mut candidate)).await?;
                    changed.extend(synced);
                    changed
                        .extend(card_room::take_renumbered(scope, [candidate.id.as_str()]).await?);
                    Ok(SyncAttempt::Done((candidate, changed)))
                })
                .await?;
            match attempt {
                SyncAttempt::Done((stored, changed)) => {
                    *block = stored;
                    return Ok(changed);
                }
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(relation_retry_exhausted())
    }

    /// Inserts or updates every block as [`Store::insert_blocks`] does, and returns the
    /// other cards of their boards the write numbered anew, as they are stored, with the
    /// cards its automations and its two-way relations changed.
    ///
    /// A card that comes without a place goes after the last of its board's; where that
    /// place would be longer than [`fvoci_model::CARD_ORDER_MAX_CHARS`], every card of
    /// the board is given a place anew first. The blocks of the write come back with the
    /// places they are stored with; whoever holds the other cards is told of them.
    ///
    /// # Errors
    ///
    /// As [`Store::insert_blocks`], and as [`Store::insert_block_renumbering`].
    pub async fn insert_blocks_renumbering(
        &self,
        blocks: &mut [Block],
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let mut candidates = blocks.to_vec();
            let attempt = self
                .transaction(async |scope| {
                    let board_ids: Vec<&str> =
                        candidates.iter().map(|b| b.container_id.as_str()).collect();
                    let locked =
                        match relation_sync::lock_with_paired_boards(scope, &board_ids, &extra)
                            .await?
                        {
                            SyncAttempt::Done(locked) => locked,
                            SyncAttempt::RetryWith(more) => {
                                return Ok(SyncAttempt::RetryWith(more));
                            }
                        };
                    let mut before_by_id: HashMap<String, Block> = HashMap::new();
                    for candidate in &candidates {
                        if candidate.block_type == BlockType::Card
                            && let Some(existing) = find_block(scope, &candidate.id).await?
                        {
                            before_by_id.insert(existing.id.clone(), existing);
                        }
                    }
                    let telling = Telling::of(scope);
                    insert_blocks(
                        scope,
                        &mut candidates,
                        user_id,
                        NewBodyFiles::Recorded,
                        telling,
                    )
                    .await?;
                    let pairs: Vec<(Option<Block>, Block)> = candidates
                        .iter()
                        .filter(|b| b.block_type == BlockType::Card)
                        .map(|after| (before_by_id.remove(&after.id), after.clone()))
                        .collect();
                    let pairs = relation_sync::with_next_cards(scope, pairs).await?;
                    let synced =
                        relation_sync::sync_cards_after_write(scope, &pairs, &locked, user_id)
                            .await?;
                    let mut changed = settle_written(scope, &mut candidates).await?;
                    changed.extend(synced);
                    let written = candidates.iter().map(|block| block.id.as_str());
                    changed.extend(card_room::take_renumbered(scope, written).await?);
                    Ok(SyncAttempt::Done((candidates, changed)))
                })
                .await?;
            match attempt {
                SyncAttempt::Done((stored, changed)) => {
                    blocks.clone_from_slice(&stored);
                    return Ok(changed);
                }
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(relation_retry_exhausted())
    }

    /// Applies `patch` as [`Store::patch_block`] does, or as
    /// [`Store::patch_block_by_agent`] does for `agent`, and returns with the block the
    /// other cards of its board the write numbered anew, as
    /// [`Store::insert_blocks_renumbering`] does: a template made a card goes last, and
    /// so does the next card of one that repeats. Its two-way relations are synced as
    /// [`Store::insert_block_renumbering`] syncs them.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_block`], and as [`Store::insert_block_renumbering`].
    pub async fn patch_block_renumbering(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        user_id: &str,
        agent: Option<ByAgent<'_>>,
    ) -> Result<(Block, Vec<Block>), StoreError> {
        let body_write = agent.map_or(BodyWrite::Whole, BodyWrite::ByAgent);
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    let boards: Vec<String> = find_container_id(scope, block_id)
                        .await?
                        .into_iter()
                        .collect();
                    let boards: Vec<&str> = boards.iter().map(String::as_str).collect();
                    let locked =
                        match relation_sync::lock_with_paired_boards(scope, &boards, &extra).await?
                        {
                            SyncAttempt::Done(locked) => locked,
                            SyncAttempt::RetryWith(more) => {
                                return Ok(SyncAttempt::RetryWith(more));
                            }
                        };
                    let before = find_block(scope, block_id).await?;
                    let telling = Telling::of(scope);
                    let mut block =
                        patch_block(scope, block_id, patch, user_id, body_write, telling).await?;
                    let written =
                        relation_sync::with_next_cards(scope, vec![(before, block.clone())])
                            .await?;
                    let synced =
                        relation_sync::sync_cards_after_write(scope, &written, &locked, user_id)
                            .await?;
                    let mut changed =
                        settle_written(scope, std::slice::from_mut(&mut block)).await?;
                    changed.extend(synced);
                    changed.extend(card_room::take_renumbered(scope, [block.id.as_str()]).await?);
                    Ok(SyncAttempt::Done((block, changed)))
                })
                .await?;
            match attempt {
                SyncAttempt::Done(result) => return Ok(result),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(relation_retry_exhausted())
    }

    /// Applies the patches of `batch` as [`Store::patch_blocks`] does, and returns the
    /// other cards of their boards the write numbered anew, as
    /// [`Store::patch_block_renumbering`] does, with their two-way relations synced.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_blocks`], and as [`Store::insert_block_renumbering`].
    pub async fn patch_blocks_renumbering(
        &self,
        batch: &BlockPatchBatch,
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_LOCK_ATTEMPTS {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    let container_ids = find_container_ids(scope, &batch.block_ids).await?;
                    let board_refs: Vec<&str> = container_ids.iter().map(String::as_str).collect();
                    let locked =
                        match relation_sync::lock_with_paired_boards(scope, &board_refs, &extra)
                            .await?
                        {
                            SyncAttempt::Done(locked) => locked,
                            SyncAttempt::RetryWith(more) => {
                                return Ok(SyncAttempt::RetryWith(more));
                            }
                        };
                    let holding = webhook_outbox::hold_changes(scope);
                    let mut named = Vec::new();
                    let mut pairs = Vec::new();
                    for (index, block_id) in batch.block_ids.iter().enumerate() {
                        let patch = batch
                            .block_patches
                            .get(index)
                            .ok_or(ContainersAndBlocksError::BlockIdsAndPatchesMismatch)?;
                        let before = find_block(scope, block_id).await?;
                        let telling = Telling::of(scope);
                        let (after, cards_named) = patch_block_naming(
                            scope,
                            block_id,
                            patch,
                            user_id,
                            BodyWrite::Whole,
                            telling,
                        )
                        .await?;
                        pairs.push((before, after));
                        named.extend(cards_named);
                    }
                    webhook_outbox::note_held_changes(scope, holding).await?;
                    card_values::check_named_cards(scope, &named).await?;
                    let pairs = relation_sync::with_next_cards(scope, pairs).await?;
                    let synced =
                        relation_sync::sync_cards_after_write(scope, &pairs, &locked, user_id)
                            .await?;
                    let mut changed: Vec<Block> = settle_written(scope, &mut [])
                        .await?
                        .into_iter()
                        .filter(|block| !batch.block_ids.contains(&block.id))
                        .collect();
                    changed.extend(synced);
                    let written = batch.block_ids.iter().map(String::as_str);
                    changed.extend(card_room::take_renumbered(scope, written).await?);
                    Ok(SyncAttempt::Done(changed))
                })
                .await?;
            match attempt {
                SyncAttempt::Done(changed) => return Ok(changed),
                SyncAttempt::RetryWith(more) => extra_boards.extend(more),
            }
        }
        Err(relation_retry_exhausted())
    }
}

/// The error of a write whose every attempt found a board paired while it waited.
fn relation_retry_exhausted() -> StoreError {
    StoreError::PairingsChanged
}
