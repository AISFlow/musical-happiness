//! The members of a block's `fields` that the server reads and writes by name. Each name
//! is said once, here, and read through [`BlockFields`]: of the fields alone, as a row
//! of the store or a patch holds them, or through the block's own methods, which say
//! what the block's type adds.

use std::collections::HashSet;

use serde_json::Value;

use super::{Block, BlockType};
use crate::{JsonMap, JsonMapMut, JsonMapRef};

/// The member that says whether a block is a template (for a card, a template of its
/// board's cards): only the JSON `true` says so.
pub const TEMPLATE_FIELD: &str = "isTemplate";

/// The member that holds the values of a card's properties, by property identifier.
/// Whatever the block's type, `properties` among its fields means card property values.
pub const CARD_VALUES_FIELD: &str = "properties";

/// The member of an attachment that names its file, by its stored name.
pub const ATTACHMENT_FILE_FIELD: &str = "fileId";

/// The member of an attachment that holds the size of its file, in bytes.
pub const ATTACHMENT_SIZE_FIELD: &str = "size";

/// The member of a card that lists blocks below it in its order.
pub const CONTENT_ORDER_FIELD: &str = "contentOrder";

/// The member of a view that names the card template its new cards are made from.
pub const DEFAULT_TEMPLATE_FIELD: &str = "defaultTemplateId";

/// The member of a view that says how it shows its cards (`board`, `table`, `gantt`,
/// `calendar`, ...).
pub const VIEW_TYPE_FIELD: &str = "viewType";

/// The member of a view that holds its filter group.
pub const VIEW_FILTER_FIELD: &str = "filter";

/// How `contentOrder` stands on a block's fields when present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentOrder<'a> {
    /// An array of block identifiers (flat strings and strings inside column arrays).
    Ids(Vec<&'a str>),
    /// Present, but not an array.
    Malformed,
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::JsonMap {}
}

/// What the server reads and writes by name of the `fields` of a block, for code that
/// holds the fields without their block. Implemented for [`JsonMap`] alone: the trait is
/// sealed. The block's methods ([`Block::is_template`], [`Block::attachment_file`],
/// [`Block::card_values`], ...) are the same reads with what the block's type says.
pub trait BlockFields: sealed::Sealed {
    /// Whether `isTemplate` is the JSON `true`: a block without it, or with another
    /// value (`"true"`, `1`), is no template.
    fn says_template(&self) -> bool;

    /// The values of the card's properties, where `properties` is an object.
    fn card_values(&self) -> Option<JsonMapRef<'_>>;

    /// The values of the card's properties to change, where `properties` is an object.
    fn card_values_mut(&mut self) -> Option<JsonMapMut<'_>>;

    /// The stored name of the file an attachment names: its `fileId`; `None` for an empty
    /// or non-string value.
    fn attachment_file(&self) -> Option<&str>;

    /// Names `stored_name` as the file of an attachment, by `fileId`.
    fn set_attachment_file(&mut self, stored_name: String);

    /// What `contentOrder` holds when present: its block identifiers, or [`ContentOrder::Malformed`]
    /// if the member is not an array.
    fn content_order(&self) -> Option<ContentOrder<'_>>;

    /// Keeps only entries of `contentOrder` (when it is an array) that are not string
    /// identifiers or satisfy `keep`.
    fn retain_content_order(&mut self, keep: impl FnMut(&str) -> bool);

    /// The card template a view makes its new cards from, where `defaultTemplateId` is
    /// a text.
    fn default_template_id(&self) -> Option<&str>;

    /// The template of [`Self::default_template_id`], to rename.
    fn default_template_id_mut(&mut self) -> Option<&mut String>;

    /// How a view shows its cards, where `viewType` is a text.
    fn view_type(&self) -> Option<&str>;

    /// The filter group of a view, where `filter` is an object.
    fn view_filter(&self) -> Option<JsonMapRef<'_>>;

    /// The filter group of a view to change, where `filter` is an object.
    fn view_filter_mut(&mut self) -> Option<JsonMapMut<'_>>;
}

impl BlockFields for JsonMap {
    fn says_template(&self) -> bool {
        self.get(TEMPLATE_FIELD) == Some(&Value::Bool(true))
    }

    fn card_values(&self) -> Option<JsonMapRef<'_>> {
        self.get(CARD_VALUES_FIELD)
            .and_then(Value::as_object)
            .map(JsonMapRef)
    }

    fn card_values_mut(&mut self) -> Option<JsonMapMut<'_>> {
        self.get_mut(CARD_VALUES_FIELD)
            .and_then(Value::as_object_mut)
            .map(JsonMapMut)
    }

    fn attachment_file(&self) -> Option<&str> {
        self.get(ATTACHMENT_FILE_FIELD)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
    }

    fn set_attachment_file(&mut self, stored_name: String) {
        self.insert(ATTACHMENT_FILE_FIELD.to_owned(), Value::String(stored_name));
    }

    fn content_order(&self) -> Option<ContentOrder<'_>> {
        let value = self.get(CONTENT_ORDER_FIELD)?;
        let Some(items) = value.as_array() else {
            return Some(ContentOrder::Malformed);
        };
        let mut ids = Vec::new();
        for item in items {
            match item {
                Value::String(id) => ids.push(id.as_str()),
                Value::Array(column) => ids.extend(column.iter().filter_map(Value::as_str)),
                _ => {}
            }
        }
        Some(ContentOrder::Ids(ids))
    }

    fn retain_content_order(&mut self, mut keep: impl FnMut(&str) -> bool) {
        if let Some(Value::Array(order)) = self.get_mut(CONTENT_ORDER_FIELD) {
            order.retain(|item| item.as_str().is_none_or(&mut keep));
        }
    }

    fn default_template_id(&self) -> Option<&str> {
        self.get(DEFAULT_TEMPLATE_FIELD).and_then(Value::as_str)
    }

    fn default_template_id_mut(&mut self) -> Option<&mut String> {
        match self.get_mut(DEFAULT_TEMPLATE_FIELD) {
            Some(Value::String(id)) => Some(id),
            _ => None,
        }
    }

    fn view_type(&self) -> Option<&str> {
        self.get(VIEW_TYPE_FIELD).and_then(Value::as_str)
    }

    fn view_filter(&self) -> Option<JsonMapRef<'_>> {
        self.get(VIEW_FILTER_FIELD)
            .and_then(Value::as_object)
            .map(JsonMapRef)
    }

    fn view_filter_mut(&mut self) -> Option<JsonMapMut<'_>> {
        self.get_mut(VIEW_FILTER_FIELD)
            .and_then(Value::as_object_mut)
            .map(JsonMapMut)
    }
}

impl Block {
    /// Whether the block's `isTemplate` is the JSON `true`, of a block of any type: for
    /// a card, that it is a template of its board's cards. A block without the field, or
    /// with another value, is no template.
    #[must_use]
    pub fn is_template(&self) -> bool {
        self.fields.says_template()
    }

    /// Makes the block a template: for a card, a template of its board's cards.
    pub fn mark_template(&mut self) {
        self.fields
            .insert(TEMPLATE_FIELD.to_owned(), Value::Bool(true));
    }

    /// The values of the card's properties, where its `properties` is an object.
    #[must_use]
    pub fn card_values(&self) -> Option<JsonMapRef<'_>> {
        self.fields.card_values()
    }

    /// The values of the card's properties to change, where its `properties` is an
    /// object.
    pub fn card_values_mut(&mut self) -> Option<JsonMapMut<'_>> {
        self.fields.card_values_mut()
    }

    /// The stored name of the file of an attachment block: its `fileId`; `None` for an
    /// empty name and for a block of another type.
    #[must_use]
    pub fn attachment_file(&self) -> Option<&str> {
        if self.block_type != BlockType::Attachment {
            return None;
        }
        self.fields.attachment_file()
    }

    /// Names `stored_name` as the file of the block, an attachment, by `fileId`.
    pub fn set_attachment_file(&mut self, stored_name: String) {
        self.fields.set_attachment_file(stored_name);
    }

    /// Takes the blocks of `ids` out of the `contentOrder` of the block, where it is an
    /// array: what is no identifier stays.
    pub fn drop_from_content_order(&mut self, ids: &HashSet<String>) {
        if ids.is_empty() {
            return;
        }
        self.fields.retain_content_order(|id| !ids.contains(id));
    }
}

/// Leaves out of `blocks` each attachment that `kept` does not keep, by the stored name
/// of its file ([`Block::attachment_file`]: `None` for one that names no file), and its
/// place in the `contentOrder` of the blocks that list it. What a copy does with an
/// attachment whose file it has no copy of: no copy names a file of another board, nor
/// an empty one. Returns the identifiers of the attachments left out.
pub fn drop_attachments(
    blocks: &mut Vec<Block>,
    kept: impl Fn(Option<&str>) -> bool,
) -> HashSet<String> {
    let mut dropped = HashSet::new();
    blocks.retain(|block| {
        let gone = block.block_type == BlockType::Attachment && !kept(block.attachment_file());
        if gone {
            dropped.insert(block.id.clone());
        }
        !gone
    });
    for block in blocks.iter_mut() {
        block.drop_from_content_order(&dropped);
    }
    dropped
}

#[cfg(test)]
mod tests;
