//! Writes of blocks that answer with the other cards of their boards they numbered anew,
//! plus any cards on paired boards updated by two-way relation sync.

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
use crate::relation_sync::{self, SyncAttempt};
use crate::webhook_outbox;

/// Maximum transaction retries if a concurrent pairing adds a board below our highest lock.
const MAX_RELATION_RETRIES: usize = 3;

impl Store {
    /// Inserts or updates `block` as [`Store::insert_block`] does, syncing paired two-way
    /// relations and returning other cards updated by automations, sync, or renumbering.
    ///
    /// # Errors
    ///
    /// As [`Store::insert_block`].
    pub async fn insert_block_renumbering(
        &self,
        block: &mut Block,
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_RELATION_RETRIES {
            let extra = extra_boards.clone();
            let mut candidate = block.clone();
            let attempt = self
                .transaction(async |scope| {
                    let locked = relation_sync::lock_with_paired_boards(
                        scope,
                        &[candidate.container_id.as_str()],
                        &extra,
                    )
                    .await?;
                    let before = find_block(scope, &candidate.id).await?;
                    insert_block(scope, &mut candidate, user_id).await?;
                    let synced = match relation_sync::sync_cards_after_write(
                        scope,
                        &[(before, candidate.clone())],
                        &locked,
                        user_id,
                    )
                    .await?
                    {
                        SyncAttempt::Done(synced) => synced,
                        SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
                    };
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

    /// Inserts or updates every block as [`Store::insert_blocks`] does, syncing paired
    /// two-way relations and returning other cards updated by automations, sync, or renumbering.
    ///
    /// # Errors
    ///
    /// As [`Store::insert_blocks`].
    pub async fn insert_blocks_renumbering(
        &self,
        blocks: &mut [Block],
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_RELATION_RETRIES {
            let extra = extra_boards.clone();
            let mut candidates = blocks.to_vec();
            let attempt = self
                .transaction(async |scope| {
                    let board_ids: Vec<&str> =
                        candidates.iter().map(|b| b.container_id.as_str()).collect();
                    let locked =
                        relation_sync::lock_with_paired_boards(scope, &board_ids, &extra).await?;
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
                    let synced = match relation_sync::sync_cards_after_write(
                        scope, &pairs, &locked, user_id,
                    )
                    .await?
                    {
                        SyncAttempt::Done(synced) => synced,
                        SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
                    };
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

    /// Applies `patch` as [`Store::patch_block`] does, syncing paired two-way relations
    /// in ascending `LockRank::Container` order.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_block`].
    pub async fn patch_block_renumbering(
        &self,
        block_id: &str,
        patch: &BlockPatch,
        user_id: &str,
        agent: Option<ByAgent<'_>>,
    ) -> Result<(Block, Vec<Block>), StoreError> {
        let body_write = agent.map_or(BodyWrite::Whole, BodyWrite::ByAgent);
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_RELATION_RETRIES {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    let locked = if let Some(cid) = find_container_id(scope, block_id).await? {
                        relation_sync::lock_with_paired_boards(scope, &[cid.as_str()], &extra)
                            .await?
                    } else {
                        BTreeSet::new()
                    };
                    let before = find_block(scope, block_id).await?;
                    let telling = Telling::of(scope);
                    let mut block =
                        patch_block(scope, block_id, patch, user_id, body_write, telling).await?;
                    let synced = match relation_sync::sync_cards_after_write(
                        scope,
                        &[(before, block.clone())],
                        &locked,
                        user_id,
                    )
                    .await?
                    {
                        SyncAttempt::Done(synced) => synced,
                        SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
                    };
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

    /// Applies the patches of `batch` as [`Store::patch_blocks`] does, syncing paired
    /// two-way relations in ascending `LockRank::Container` order.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_blocks`].
    pub async fn patch_blocks_renumbering(
        &self,
        batch: &BlockPatchBatch,
        user_id: &str,
    ) -> Result<Vec<Block>, StoreError> {
        let mut extra_boards = BTreeSet::new();
        for _ in 0..MAX_RELATION_RETRIES {
            let extra = extra_boards.clone();
            let attempt = self
                .transaction(async |scope| {
                    let container_ids = find_container_ids(scope, &batch.block_ids).await?;
                    let board_refs: Vec<&str> = container_ids.iter().map(String::as_str).collect();
                    let locked =
                        relation_sync::lock_with_paired_boards(scope, &board_refs, &extra).await?;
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
                    let synced = match relation_sync::sync_cards_after_write(
                        scope, &pairs, &locked, user_id,
                    )
                    .await?
                    {
                        SyncAttempt::Done(synced) => synced,
                        SyncAttempt::RetryWith(more) => return Ok(SyncAttempt::RetryWith(more)),
                    };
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

fn relation_retry_exhausted() -> StoreError {
    StoreError::Database(sqlx::Error::Protocol(
        "relation lock set changed concurrently; please retry".to_owned(),
    ))
}
