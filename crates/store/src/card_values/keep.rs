//! Filters copied or template-instantiated card relation links to existing target cards.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockType, CardPropertyDefinition, PropertyType, RELATION_LIMIT, relation_link_card,
};
use serde_json::Value;

use super::types_on_board;
use crate::db::Scope;
use crate::error::StoreError;

/// Leaves out of the relation values of copied blocks of a board what names no card of
/// the board each property names (its own, or the one it is paired with), in the trash
/// or out of it, nor a card among `blocks`, and of the rest what is past
/// [`fvoci_model::RELATION_LIMIT`]: copies of cards stored before the rules may name
/// cards that are gone for good, or blocks that are no cards. A copy that names another
/// copy (a sub-card of the card copied with it) keeps it, before the copies are stored as
/// after.
pub(crate) async fn keep_cards_of_board(
    scope: &mut Scope<'_>,
    blocks: &mut [Block],
    board_id: &str,
    definitions: &[CardPropertyDefinition],
) -> Result<(), StoreError> {
    let targets: HashMap<&str, &str> = definitions
        .iter()
        .filter(|d| !d.id.is_empty() && d.property_type == PropertyType::Relation)
        .map(|d| {
            (
                d.id.as_str(),
                d.paired_board_id.as_deref().unwrap_or(board_id),
            )
        })
        .collect();
    let mut by_board: HashMap<&str, HashSet<String>> = HashMap::new();
    for block in blocks.iter() {
        let Some(values) = block.card_values() else {
            continue;
        };
        for (&prop, &target_board) in &targets {
            if let Some(items) = values.0.get(prop).and_then(Value::as_array) {
                by_board.entry(target_board).or_default().extend(
                    items
                        .iter()
                        .filter_map(relation_link_card)
                        .map(str::to_owned),
                );
            }
        }
    }
    if by_board.is_empty() {
        return Ok(());
    }
    let mut types_by_board: HashMap<&str, HashMap<String, BlockType>> = HashMap::new();
    for (target_board, ids) in by_board {
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        types_by_board.insert(
            target_board,
            types_on_board(scope, target_board, &refs).await?,
        );
    }
    let copied: HashSet<String> = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Card)
        .map(|b| b.id.clone())
        .collect();
    for block in blocks.iter_mut() {
        let Some(values) = block.card_values_mut() else {
            continue;
        };
        for (&prop, &target_board) in &targets {
            let found = types_by_board.get(target_board);
            if let Some(Value::Array(items)) = values.0.get_mut(prop) {
                items.retain(|item| {
                    relation_link_card(item).is_some_and(|id| {
                        found.and_then(|m| m.get(id)) == Some(&BlockType::Card)
                            || (target_board == board_id && copied.contains(id))
                    })
                });
                items.truncate(RELATION_LIMIT);
            }
        }
    }
    Ok(())
}
