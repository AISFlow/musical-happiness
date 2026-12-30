//! A partial update of a block: what a patch changes of it, and the batch of them a request sends.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(doc)]
use super::BlockType;
use super::{Block, BlockFields, CARD_VALUES_FIELD};
use crate::body::{Body, BodyChange};
use crate::{JsonMap, JsonMapMut};

/// A partial update of a [`Block`]. Absent members leave the block unchanged. A block's
/// [`BlockType`] is fixed when the block is created and cannot be patched.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct BlockPatch {
    /// The new parent identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The new title (at most 16,383 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 16_383)]
    pub title: Option<String>,
    /// Fields to set, replacing any existing value under the same key.
    #[schema(value_type = Object)]
    pub updated_fields: JsonMap,
    /// Keys of fields to remove.
    pub deleted_fields: Vec<String>,
    /// The new body of a card or a comment; `null` takes the body away. Sent only with
    /// `readAt` (400 naming `readAt` without it).
    #[serde(skip_serializing_if = "BodyChange::is_keep")]
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// The `updatedAt` of the block as the client read it. If the block has changed
    /// since, the patch is refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    /// Card property values to set and remove, merged into the values the block has
    /// when it is patched: what `patchCard` sends. Not a member of a block patch's JSON.
    #[serde(skip)]
    pub property_changes: PropertyChanges,
}

/// Changes to the property values of a card, by property identifier: the values to set,
/// then the ones to remove. The values that are named in neither stay.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PropertyChanges {
    /// Values to set, each replacing the value of its property.
    pub updated: JsonMap,
    /// Properties whose value is removed.
    pub deleted: Vec<String>,
}

impl PropertyChanges {
    /// Sets the updated values in `values`, then removes the deleted ones.
    pub fn apply_to<'v>(&self, values: impl Into<JsonMapMut<'v>>) {
        let values = values.into().0;
        for (id, value) in &self.updated {
            values.insert(id.clone(), value.clone());
        }
        for id in &self.deleted {
            values.remove(id);
        }
    }

    /// Applies the changes to the `properties` field of a block's fields, made an empty
    /// object first if it is absent or no object and there is a value to set.
    fn apply_to_fields(&self, fields: &mut JsonMap) {
        if fields.card_values().is_none() {
            if self.updated.is_empty() {
                return;
            }
            fields.insert(CARD_VALUES_FIELD.to_owned(), Value::from(JsonMap::new()));
        }
        if let Some(values) = fields.card_values_mut() {
            self.apply_to(values);
        }
    }
}

impl BlockPatch {
    /// Applies the patch to `block`.
    ///
    /// Updated fields are written before deleted fields are removed, so a key listed in
    /// both ends up removed.
    pub fn apply(&self, block: &mut Block) {
        if let Some(parent_id) = &self.parent_id {
            block.parent_id.clone_from(parent_id);
        }
        if let Some(title) = &self.title {
            block.title.clone_from(title);
        }
        for (key, value) in &self.updated_fields {
            block.fields.insert(key.clone(), value.clone());
        }
        for key in &self.deleted_fields {
            block.fields.remove(key);
        }
        self.property_changes.apply_to_fields(&mut block.fields);
        self.body.apply_to(&mut block.body);
    }
}

/// A batch of block identifiers and the patch to apply to each, matched by position.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct BlockPatchBatch {
    /// The identifiers of the blocks to patch.
    pub block_ids: Vec<String>,
    /// The patches, one per identifier.
    pub block_patches: Vec<BlockPatch>,
}
