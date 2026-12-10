//! The commit of an autofill: what was generated is written once the board, the
//! property and each card are read again, all of it in one transaction or none.

use std::collections::{HashMap, HashSet};

use fvoci_model::ai::{BoardAiAutofillItem, BoardAiAutofillStatus, BoardAiAutofillValue};
use fvoci_model::{
    Block, BlockPatchBatch, CARD_VALUES_FIELD, CardPatch, CardPropertyDefinition, JsonMap,
};

use super::{
    AUTOFILL_DENIED, App, ensure_live_board, property_value, refuse_property,
    resolve_writable_property, skipped_item,
};
use crate::app::ChangeNotification;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl App {
    /// Re-verifies board edit permission, live property definition, and live cards before
    /// writing all generated property values in one atomic transaction (TOCTOU-safe).
    pub(super) async fn commit_autofill_updates(
        &self,
        user_id: &str,
        board_id: &str,
        initial_property: &CardPropertyDefinition,
        read_cards: &[Block],
        items: &mut [BoardAiAutofillItem],
    ) -> Result<(), AppError> {
        if !items
            .iter()
            .any(|item| item.status == BoardAiAutofillStatus::Updated && item.value.is_some())
        {
            return Ok(());
        }

        let live_on = self.reach(user_id, board_id).await?;
        let live_board = live_on.require(ContainerPermission::ManageCards, AUTOFILL_DENIED)?;
        ensure_live_board(live_board)?;
        let live_property = resolve_writable_property(live_board, &initial_property.id)?;
        if live_property.property_type != initial_property.property_type {
            return Err(refuse_property(
                "property type changed while autofill was running",
            ));
        }

        let candidate_ids: Vec<String> = items
            .iter()
            .filter(|item| item.status == BoardAiAutofillStatus::Updated)
            .map(|item| item.card_id.clone())
            .collect();
        let live_blocks = self.store().get_blocks_by_ids(&candidate_ids).await?;
        let live_cards: HashMap<String, Block> = live_blocks
            .into_iter()
            .filter(|block| {
                block.container_id == board_id
                    && block.block_type == fvoci_model::BlockType::Card
                    && !block.is_template()
            })
            .map(|block| (block.id.clone(), block))
            .collect();

        let batch = patches_of(items, &live_cards, live_property, read_cards)?;
        if batch.block_ids.is_empty() {
            return Ok(());
        }
        self.patch_blocks(
            &live_board.workspace_id,
            &batch,
            user_id,
            ChangeNotification::Send,
        )
        .await?;
        Ok(())
    }
}

/// The patches of the cards `items` updated that are still to be written, each item of a
/// card left out made `skipped` with why: the card is gone, its value changed since it
/// was read (`read_cards`), none of its options is there any more, the value holds what
/// no card may (`U+0000`), or it would make the card too large.
fn patches_of(
    items: &mut [BoardAiAutofillItem],
    live_cards: &HashMap<String, Block>,
    live_property: &CardPropertyDefinition,
    read_cards: &[Block],
) -> Result<BlockPatchBatch, AppError> {
    let live_option_ids: HashSet<&str> = live_property
        .options
        .iter()
        .map(|opt| opt.id.as_str())
        .collect();
    let mut block_ids = Vec::new();
    let mut block_patches = Vec::new();
    for item in items.iter_mut() {
        if item.status != BoardAiAutofillStatus::Updated {
            continue;
        }
        let Some(live_card) = live_cards.get(&item.card_id) else {
            *item = skipped_item(&item.card_id, "card_deleted");
            continue;
        };
        // Written over meanwhile: the newer value stays. (Between this read and the
        // write below is one round trip, not the minutes of the generation.)
        let read = read_cards
            .iter()
            .find(|card| card.id == item.card_id)
            .and_then(|card| property_value(card, &live_property.id));
        if property_value(live_card, &live_property.id) != read {
            *item = skipped_item(&item.card_id, "changed");
            continue;
        }
        if let Some(BoardAiAutofillValue::Options(ids)) = &mut item.value {
            ids.retain(|id| live_option_ids.contains(id.as_str()));
            if ids.is_empty() {
                *item = skipped_item(&item.card_id, "no_matching_options");
                continue;
            }
        }
        let Some(value) = &item.value else {
            continue;
        };
        // One card the value cannot be stored in is left out, not the batch refused.
        if matches!(value, BoardAiAutofillValue::Text(text) if text.contains('\0')) {
            *item = skipped_item(&item.card_id, "invalid_value");
            continue;
        }
        let value = autofill_value_to_json(value);
        // One card the value would make too large is left out, not the batch refused.
        if !fits_with(live_card, &live_property.id, &value) {
            *item = skipped_item(&item.card_id, "too_long");
            continue;
        }
        let mut updated_properties = JsonMap::new();
        updated_properties.insert(live_property.id.clone(), value);
        let patch = CardPatch {
            updated_properties,
            ..CardPatch::default()
        }
        .to_block_patch()?;
        block_ids.push(item.card_id.clone());
        block_patches.push(patch);
    }

    Ok(BlockPatchBatch {
        block_ids,
        block_patches,
    })
}

fn autofill_value_to_json(value: &BoardAiAutofillValue) -> serde_json::Value {
    match value {
        BoardAiAutofillValue::Text(text) => serde_json::Value::String(text.clone()),
        BoardAiAutofillValue::Options(ids) => {
            serde_json::Value::Array(ids.iter().cloned().map(serde_json::Value::String).collect())
        }
    }
}

/// Whether `card`'s fields stay within what a card may hold with `value` as the
/// property `property_id`.
fn fits_with(card: &Block, property_id: &str, value: &serde_json::Value) -> bool {
    let mut fields = card.fields.clone();
    let values = fields
        .entry(CARD_VALUES_FIELD)
        .or_insert_with(|| serde_json::Value::Object(JsonMap::new()));
    if let Some(values) = values.as_object_mut() {
        values.insert(property_id.to_owned(), value.clone());
    }
    serde_json::to_string(&fields)
        .is_ok_and(|json| json.chars().count() <= card.block_type.fields_max_chars())
}

#[cfg(test)]
mod tests {
    use fvoci_model::{BlockType, PropertyType};
    use serde_json::json;

    use super::*;

    fn card(id: &str, summary: Option<&str>) -> Block {
        let mut fields = JsonMap::new();
        if let Some(text) = summary {
            fields.insert(CARD_VALUES_FIELD.to_owned(), json!({ "p": text }));
        }
        Block {
            id: id.to_owned(),
            container_id: "board".to_owned(),
            block_type: BlockType::Card,
            fields,
            ..Block::default()
        }
    }

    fn updated(card_id: &str, text: String) -> BoardAiAutofillItem {
        BoardAiAutofillItem {
            card_id: card_id.to_owned(),
            status: BoardAiAutofillStatus::Updated,
            value: Some(BoardAiAutofillValue::Text(text)),
            reason: None,
        }
    }

    #[test]
    fn a_card_left_out_says_why_and_leaves_the_others_written() {
        let property = CardPropertyDefinition::new("p", "요약", PropertyType::Text);
        let read: Vec<Block> = ["kept", "changed", "deleted", "large", "nul"]
            .into_iter()
            .map(|id| card(id, None))
            .collect();
        let live: HashMap<String, Block> = [
            card("kept", None),
            card("changed", Some("사람이 쓴 값")),
            card("large", None),
            card("nul", None),
        ]
        .into_iter()
        .map(|block| (block.id.clone(), block))
        .collect();
        let too_large = "가".repeat(BlockType::Card.fields_max_chars());
        let mut items = vec![
            updated("kept", "요약".to_owned()),
            updated("changed", "요약".to_owned()),
            updated("deleted", "요약".to_owned()),
            updated("large", too_large),
            updated("nul", "a\u{0}b".to_owned()),
        ];
        let batch = patches_of(&mut items, &live, &property, &read).expect("patches");
        assert_eq!(batch.block_ids, vec!["kept"]);
        let said: Vec<_> = items
            .iter()
            .map(|item| (item.card_id.as_str(), item.status, item.reason.as_deref()))
            .collect();
        let skipped = BoardAiAutofillStatus::Skipped;
        assert_eq!(
            said,
            vec![
                ("kept", BoardAiAutofillStatus::Updated, None),
                ("changed", skipped, Some("changed")),
                ("deleted", skipped, Some("card_deleted")),
                ("large", skipped, Some("too_long")),
                ("nul", skipped, Some("invalid_value")),
            ]
        );
    }
}
