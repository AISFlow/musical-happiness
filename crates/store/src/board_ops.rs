//! Atomic board operations: pre-copied card duplication, multi-card view moves, batch
//! card delete/restore, fractional-indexed board views, and verified card attachments.
//!
//! Each lives in a module of its own; what more than one of them asks of the board (a
//! batch of card identifiers, the board's lock, one of its views) is here.

mod attachments;
mod card_batches;
mod card_moves;
mod duplicate;
mod views;

use std::collections::HashSet;

use fvoci_model::{
    Block, BlockType, ContainerKind, MAX_CARD_BATCH, RefusalReason, Refusals, is_id,
};

use crate::blocks;
use crate::containers;
use crate::db::Scope;
use crate::error::StoreError;

pub use card_moves::MovedCards;
pub use duplicate::PreparedCardDuplicate;

fn validate_card_id_batch(card_ids: &[String]) -> Result<(), Refusals> {
    let mut refused = Refusals::new();
    if card_ids.is_empty() {
        refused.refuse(
            "cardIds",
            RefusalReason::Required,
            "at least one card ID is required",
        );
        return Err(refused);
    }
    if card_ids.len() > MAX_CARD_BATCH {
        refused.refuse(
            "cardIds",
            RefusalReason::TooLong,
            format!("at most {MAX_CARD_BATCH} card IDs are allowed"),
        );
        return Err(refused);
    }
    let mut seen = HashSet::with_capacity(card_ids.len());
    for (idx, id) in card_ids.iter().enumerate() {
        if !is_id(id) {
            refused.refuse_at(
                format!("/cardIds/{idx}"),
                RefusalReason::InvalidFormat,
                "must be a valid identifier",
            );
        } else if !seen.insert(id.as_str()) {
            refused.refuse_at(
                format!("/cardIds/{idx}"),
                RefusalReason::Invalid,
                "duplicate card identifier",
            );
        }
    }
    refused.into_result()
}

async fn lock_live_board(scope: &mut Scope<'_>, board_id: &str) -> Result<(), StoreError> {
    match containers::lock_container_of_kind(scope, board_id).await? {
        Some(ContainerKind::Board) => Ok(()),
        _ => Err(StoreError::not_found(format_args!("board ID={board_id}"))),
    }
}

async fn find_board_view(
    scope: &mut Scope<'_>,
    board_id: &str,
    view_id: &str,
) -> Result<Block, StoreError> {
    blocks::find_block(scope, view_id)
        .await?
        .filter(|b| b.container_id == board_id && b.block_type == BlockType::View)
        .ok_or_else(|| StoreError::not_found(format_args!("view ID={view_id}")))
}
