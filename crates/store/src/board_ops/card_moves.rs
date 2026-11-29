//! Cards moved in a view of their board: placed in its `cardOrder` after a card of the
//! board, and given a value of the property the view groups them by, all in one
//! transaction.

use std::collections::HashSet;

use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, CardMovesRequest, JsonMap, PropertyChanges,
    RefusalReason, Refusals, is_id,
};
use serde_json::Value;

use super::{find_board_view, lock_live_board, validate_card_id_batch};
use crate::blocks::{self, OLDEST_FIRST, patch_block};
use crate::body_versions::BodyWrite;
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::notification_noting::Telling;
use crate::{Store, containers};

/// What [`Store::move_cards_in_view`] wrote, and the moved cards as they were before.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MovedCards {
    /// The view, with the cards in its `cardOrder` where they were put.
    pub view: Block,
    /// The moved cards as they were before the move, read under the board's lock once
    /// every one of them was found on the board, where the move may complete them: the
    /// view groups them by the property of the board's rule of done. Empty otherwise,
    /// for a move that cannot complete a card makes no next card.
    pub before: Vec<Block>,
    /// The moved cards as the move left them, in the order of the request; empty where
    /// it gave them no value (no `groupPropertyId`).
    pub updated: Vec<Block>,
}

impl Store {
    /// Atomically moves `1..=200` cards in `view_id` of `board_id`, optionally updating a
    /// grouping property on every moved card (with full property validation and assignee
    /// notifications) and updating `view.fields.cardOrder`.
    ///
    /// Every identifier is checked to name a live card of the board, under the board's
    /// lock, before anything of what it names is read: one of another board, of a
    /// board the caller may not read, and one of nothing are refused alike.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] for duplicate/out-of-range `cardIds`, a `cardId`
    /// that names no live non-template card of the board, an invalid
    /// `groupPropertyId`, or a deleted/foreign `afterCardId`, [`StoreError::NotFound`] if
    /// the board or view does not exist, and [`StoreError::InvalidBlock`] if `groupValue`
    /// fails card property validation.
    pub async fn move_cards_in_view(
        &self,
        board_id: &str,
        view_id: &str,
        request: &CardMovesRequest,
        user_id: &str,
    ) -> Result<MovedCards, StoreError> {
        validate_card_id_batch(&request.card_ids)?;
        self.transaction(async |scope| {
            lock_live_board(scope, board_id).await?;
            let board = containers::get_container(scope, board_id).await?;
            let view = find_board_view(scope, board_id, view_id).await?;
            verify_after_card(
                scope,
                board_id,
                &request.card_ids,
                request.after_card_id.as_deref(),
            )
            .await?;
            verify_live_board_cards(scope, board_id, &request.card_ids).await?;
            // The rule of done as the lock holds it: moved to its column, a card that
            // repeats makes its next one.
            let completes = board.done_when.as_ref().is_some_and(|rule| {
                request.group_property_id.as_deref() == Some(rule.property_id.as_str())
            });
            let before = if completes {
                board_cards(scope, board_id, &request.card_ids).await?
            } else {
                Vec::new()
            };

            let updated = update_moved_cards_group(
                scope,
                &board.card_properties,
                &request.card_ids,
                request.group_property_id.as_deref(),
                request.group_value.as_ref(),
                user_id,
            )
            .await?;

            let next_order = compute_next_card_order(
                scope,
                board_id,
                &view.fields,
                &request.card_ids,
                request.after_card_id.as_deref(),
            )
            .await?;
            let mut view_patch = BlockPatch::default();
            view_patch.updated_fields.insert(
                "cardOrder".to_owned(),
                Value::Array(next_order.into_iter().map(Value::String).collect()),
            );
            let view = patch_block(
                scope,
                view_id,
                &view_patch,
                user_id,
                BodyWrite::Whole,
                Telling::Nobody,
            )
            .await?;
            Ok(MovedCards {
                view,
                before,
                updated,
            })
        })
        .await
    }
}

/// The cards of `card_ids` on the board as they are now: asked once
/// [`verify_live_board_cards`] found each of them there, and of the board alone.
async fn board_cards(
    scope: &mut Scope<'_>,
    board_id: &str,
    card_ids: &[String],
) -> Result<Vec<Block>, StoreError> {
    let mut sql = blocks::select_blocks(scope);
    sql.push_bind(" WHERE container_id = ", Id(board_id))
        .push(" AND id IN (")
        .bind_list(card_ids.iter().map(|id| Id(id)))
        .push(")")
        .push(OLDEST_FIRST);
    blocks::fetch_blocks(scope, sql).await
}

async fn verify_after_card(
    scope: &mut Scope<'_>,
    board_id: &str,
    moved_ids: &[String],
    after_card_id: Option<&str>,
) -> Result<(), StoreError> {
    let Some(after_id) = after_card_id.filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if !is_id(after_id) || moved_ids.iter().any(|id| id == after_id) {
        let mut refused = Refusals::new();
        refused.refuse(
            "afterCardId",
            RefusalReason::Invalid,
            "afterCardId must name a live card on the board outside cardIds",
        );
        return Err(refused.into());
    }
    let valid = blocks::find_block(scope, after_id).await?.is_some_and(|b| {
        b.container_id == board_id && b.block_type == BlockType::Card && !b.is_template()
    });
    if !valid {
        let mut refused = Refusals::new();
        refused.refuse(
            "afterCardId",
            RefusalReason::Invalid,
            "afterCardId must name a live non-template card on this board",
        );
        return Err(refused.into());
    }
    Ok(())
}

async fn verify_live_board_cards(
    scope: &mut Scope<'_>,
    board_id: &str,
    card_ids: &[String],
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id, type, fields FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push(" AND id IN (")
        .bind_list(card_ids.iter().map(|id| Id(id)))
        .push(")");
    let rows = scope.fetch_all(sql).await?;
    let mut valid_ids = HashSet::with_capacity(rows.len());
    for row in &rows {
        let id = row.id(0)?;
        let kind = blocks::block_type_column(row, 1, "type")?;
        let fields = row.json_map(2, "fields")?;
        if kind == BlockType::Card && fields.get("isTemplate") != Some(&Value::Bool(true)) {
            valid_ids.insert(id);
        }
    }
    if valid_ids.len() != card_ids.len() {
        let mut refused = Refusals::new();
        refused.refuse(
            "cardIds",
            RefusalReason::Invalid,
            "every cardId must name a live non-template card on this board",
        );
        return Err(refused.into());
    }
    Ok(())
}

async fn update_moved_cards_group(
    scope: &mut Scope<'_>,
    definitions: &[fvoci_model::CardPropertyDefinition],
    card_ids: &[String],
    group_property_id: Option<&str>,
    group_value: Option<&Value>,
    user_id: &str,
) -> Result<Vec<Block>, StoreError> {
    let Some(prop_id) = group_property_id.filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let Some(def) = definitions.iter().find(|d| d.id == prop_id) else {
        let mut refused = Refusals::new();
        refused.refuse(
            "groupPropertyId",
            RefusalReason::Invalid,
            "unknown card property on this board",
        );
        return Err(refused.into());
    };
    if matches!(
        def.property_type,
        fvoci_model::PropertyType::CreatedTime
            | fvoci_model::PropertyType::CreatedBy
            | fvoci_model::PropertyType::UpdatedTime
            | fvoci_model::PropertyType::UpdatedBy
    ) {
        let mut refused = Refusals::new();
        refused.refuse(
            "groupPropertyId",
            RefusalReason::Invalid,
            "automatic metadata properties cannot be modified",
        );
        return Err(refused.into());
    }
    let mut prop_changes = PropertyChanges::default();
    match group_value {
        None | Some(Value::Null) => {
            prop_changes.deleted.push(prop_id.to_owned());
        }
        Some(Value::String(s)) if s.is_empty() => {
            prop_changes.deleted.push(prop_id.to_owned());
        }
        Some(Value::Array(arr)) if arr.is_empty() => {
            prop_changes.deleted.push(prop_id.to_owned());
        }
        Some(val) => {
            let mut check_map = JsonMap::new();
            check_map.insert(prop_id.to_owned(), val.clone());
            fvoci_model::validate_card_property_values(&check_map).map_err(|err| {
                StoreError::InvalidBlock {
                    id: card_ids[0].clone(),
                    source: BlockError::from(err),
                }
            })?;
            prop_changes.updated.insert(prop_id.to_owned(), val.clone());
        }
    }
    let patch = BlockPatch {
        property_changes: prop_changes,
        ..BlockPatch::default()
    };
    let telling = Telling::of(scope);
    let mut updated = Vec::with_capacity(card_ids.len());
    for card_id in card_ids {
        updated
            .push(patch_block(scope, card_id, &patch, user_id, BodyWrite::Whole, telling).await?);
    }
    Ok(updated)
}

async fn compute_next_card_order(
    scope: &mut Scope<'_>,
    board_id: &str,
    view_fields: &JsonMap,
    moved_ids: &[String],
    after_card_id: Option<&str>,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT id, fields FROM blocks WHERE container_id = ");
    sql.bind(Id(board_id))
        .push_bind(" AND type = ", BlockType::Card.as_str())
        .push(OLDEST_FIRST);
    let mut live_ids = Vec::new();
    let mut live_set = HashSet::new();
    for row in scope.fetch_all(sql).await? {
        let id = row.id(0)?;
        let fields = row.json_map(1, "fields")?;
        if fields.get("isTemplate") != Some(&Value::Bool(true)) {
            live_set.insert(id.clone());
            live_ids.push(id);
        }
    }
    let moved_set: HashSet<&str> = moved_ids.iter().map(String::as_str).collect();
    let mut order = Vec::with_capacity(live_ids.len());
    let mut seen = HashSet::with_capacity(live_ids.len());
    if let Some(existing) = view_fields.get("cardOrder").and_then(Value::as_array) {
        for item in existing {
            if let Some(id) = item.as_str()
                && live_set.contains(id)
                && seen.insert(id.to_owned())
                && !moved_set.contains(id)
            {
                order.push(id.to_owned());
            }
        }
    }
    for id in live_ids {
        if seen.insert(id.clone()) && !moved_set.contains(id.as_str()) {
            order.push(id);
        }
    }
    let insert_idx = match after_card_id {
        Some("") => 0,
        Some(after_id) => order
            .iter()
            .position(|id| id == after_id)
            .map_or(order.len(), |idx| idx + 1),
        None => order.len(),
    };
    order.splice(insert_idx..insert_idx, moved_ids.iter().cloned());
    Ok(order)
}
