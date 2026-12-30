//! The cycles of an active Gantt dependency relation: no write of a value or of a view, and
//! no restore, may close one.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockFields, BlockType, JsonMap, RelationError, RelationProblem, closes_relation_cycle,
    gantt_dependency_property_ids, relation_link_card,
};
use serde_json::Value;

use super::{NamedCards, gantt_dep_of};
use crate::containers;
use crate::db::{Id, Scope};
use crate::error::StoreError;

pub(super) async fn check_gantt_dependency_cycles(
    scope: &mut Scope<'_>,
    named: &[NamedCards],
) -> Result<(), StoreError> {
    let mut boards_seen = HashSet::new();
    for entry in named {
        if entry.board_id != entry.source_board_id || !boards_seen.insert(entry.board_id.as_str()) {
            continue;
        }
        let board_id = entry.board_id.as_str();
        let Some(board) = containers::find_container(scope, board_id).await? else {
            continue;
        };
        let views = live_view_fields(scope, board_id).await?;
        let active_deps = gantt_dependency_property_ids(&views, &board.card_properties);
        if active_deps.is_empty() {
            continue;
        }
        let mut checked_props: HashMap<&str, HashMap<String, Vec<String>>> = HashMap::new();
        for item in named
            .iter()
            .filter(|n| n.board_id == board_id && n.source_board_id == board_id)
        {
            if !active_deps.contains(item.property.as_str()) {
                continue;
            }
            let preds_by_card = if let Some(map) = checked_props.get(item.property.as_str()) {
                map
            } else {
                let map = load_predecessors_map(scope, board_id, &item.property).await?;
                checked_props.entry(item.property.as_str()).or_insert(map)
            };
            if let Some(preds) = preds_by_card.get(&item.block_id)
                && closes_relation_cycle(preds_by_card, &item.block_id, preds)
            {
                return Err(StoreError::InvalidBlock {
                    id: item.block_id.clone(),
                    source: RelationError::new(&item.property, RelationProblem::Cycle).into(),
                });
            }
        }
    }
    Ok(())
}

/// Checks, once every block a restore brings back is live again, that they close no
/// cycle of an active Gantt dependency relation of their board, as a write of a card's
/// value or of a view's dependency would not (`check_named_cards`, `check_written_view`):
/// a value may name a card in the trash, so a cycle can wait there for its last card.
/// A card that came back closes no cycle through itself; a Gantt view that came back
/// makes its relation active, which no cycle of the board may then be in.
///
/// # Errors
///
/// Returns [`StoreError::NotRestorable`] naming the block that would close the cycle;
/// the caller's transaction then brings nothing back.
pub(crate) async fn check_restored_dependencies(
    scope: &mut Scope<'_>,
    restored: &[Block],
) -> Result<(), StoreError> {
    let boards: std::collections::BTreeSet<&str> = restored
        .iter()
        .filter(|block| matches!(block.block_type, BlockType::Card | BlockType::View))
        .map(|block| block.container_id.as_str())
        .collect();
    for board_id in boards {
        let Some(board) = containers::find_container(scope, board_id).await? else {
            continue;
        };
        let views = live_view_fields(scope, board_id).await?;
        let active = gantt_dependency_property_ids(&views, &board.card_properties);
        let on_board = || {
            restored
                .iter()
                .filter(|block| block.container_id == board_id)
        };
        for dep_id in active {
            let view = on_board().find(|block| {
                block.block_type == BlockType::View && gantt_dep_of(&block.fields) == Some(dep_id)
            });
            // A card with no predecessor of the relation is in no cycle of it: where no
            // view of it comes back either, nothing restored can close one, and the
            // board's cards are not read (an undo of a plain card on a board of
            // thousands).
            let touched = view.is_some()
                || on_board().any(|block| {
                    block.block_type == BlockType::Card
                        && predecessors_of(&block.fields, dep_id).next().is_some()
                });
            if !touched {
                continue;
            }
            let preds_by_card = load_predecessors_map(scope, board_id, dep_id).await?;
            let closes = |card_id: &str| {
                preds_by_card
                    .get(card_id)
                    .is_some_and(|preds| closes_relation_cycle(&preds_by_card, card_id, preds))
            };
            let at_fault = match view {
                Some(view) => preds_by_card
                    .keys()
                    .any(|card_id| closes(card_id))
                    .then_some(view),
                None => on_board()
                    .find(|block| block.block_type == BlockType::Card && closes(&block.id)),
            };
            if let Some(block) = at_fault {
                return Err(StoreError::NotRestorable {
                    id: block.id.clone(),
                    source: RelationError::new(dep_id, RelationProblem::Cycle).into(),
                });
            }
        }
    }
    Ok(())
}

pub(super) async fn board_has_relation_cycle(
    scope: &mut Scope<'_>,
    board_id: &str,
    property_id: &str,
) -> Result<bool, StoreError> {
    let preds_by_card = load_predecessors_map(scope, board_id, property_id).await?;
    Ok(preds_by_card
        .iter()
        .any(|(card_id, preds)| closes_relation_cycle(&preds_by_card, card_id, preds)))
}

async fn live_view_fields(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<Vec<JsonMap>, StoreError> {
    let mut sql = scope.sql("SELECT fields FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND type = ", BlockType::View.as_str());
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| row.json_map(0, "fields"))
        .collect()
}

async fn load_predecessors_map(
    scope: &mut Scope<'_>,
    board_id: &str,
    property_id: &str,
) -> Result<HashMap<String, Vec<String>>, StoreError> {
    let mut sql = scope.sql("SELECT id, fields FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND type = ", BlockType::Card.as_str());
    let mut map = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        let card_id = row.id(0)?;
        let fields = row.json_map(1, "fields")?;
        let preds: Vec<String> = predecessors_of(&fields, property_id)
            .map(str::to_owned)
            .collect();
        if !preds.is_empty() {
            map.insert(card_id, preds);
        }
    }
    Ok(map)
}

/// The cards a card's value of the relation `property_id` names, which are its
/// predecessors where the relation is a Gantt dependency; none for a template, which is
/// in no relation's graph.
fn predecessors_of<'a>(
    fields: &'a JsonMap,
    property_id: &str,
) -> impl Iterator<Item = &'a str> + use<'a> {
    let items = if fields.says_template() {
        None
    } else {
        fields
            .card_values()
            .and_then(|values| values.0.get(property_id))
            .and_then(Value::as_array)
    };
    items.into_iter().flatten().filter_map(relation_link_card)
}
