//! The iCalendar `UID`s of a board's cards: an `.ics` appended onto a board leaves out
//! the events whose `UID` a card of the board already has, with the sub-cards and comments
//! under them.

use std::collections::HashSet;

use fvoci_model::{Block, BlockType, RECURRENCE_FIELD};
use serde_json::Value;

use super::personal_imports::ICS_UID_FIELD;
use crate::db::{Id, Scope};
use crate::error::StoreError;

/// Whether `block` is a card that repeats.
pub(super) fn repeats(block: &Block) -> bool {
    block.block_type == BlockType::Card && block.fields.contains_key(RECURRENCE_FIELD)
}

pub(super) async fn read_existing_ics_uids(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<HashSet<String>, StoreError> {
    let mut sql = scope.sql("SELECT fields->>'icsUid' FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND type = ", BlockType::Card.as_str())
        .push(" AND fields->>'icsUid' IS NOT NULL");
    let mut uids = HashSet::new();
    for row in scope.fetch_all(sql).await? {
        if let Some(uid) = row.opt_text(0)?.filter(|u| !u.is_empty()) {
            uids.insert(uid);
        }
    }
    Ok(uids)
}

pub(super) fn filter_duplicate_ics_blocks(
    blocks: Vec<Block>,
    existing_uids: &HashSet<String>,
) -> (Vec<Block>, Vec<(String, String)>) {
    let mut skipped_ids = HashSet::new();
    let mut skipped_duplicates = Vec::new();
    let mut seen_in_batch = HashSet::new();
    let mut kept = Vec::with_capacity(blocks.len());
    for block in blocks {
        if block.block_type == BlockType::Card
            && let Some(uid) = block
                .fields
                .get(ICS_UID_FIELD)
                .and_then(Value::as_str)
                .filter(|u| !u.is_empty())
            && (existing_uids.contains(uid) || !seen_in_batch.insert(uid.to_owned()))
        {
            skipped_ids.insert(block.id);
            skipped_duplicates.push((uid.to_owned(), block.title));
            continue;
        }
        kept.push(block);
    }
    if !skipped_ids.is_empty() {
        loop {
            let before = kept.len();
            kept.retain(|block| {
                if !block.parent_id.is_empty() && skipped_ids.contains(&block.parent_id) {
                    skipped_ids.insert(block.id.clone());
                    false
                } else {
                    true
                }
            });
            if kept.len() == before {
                break;
            }
        }
    }
    (kept, skipped_duplicates)
}
