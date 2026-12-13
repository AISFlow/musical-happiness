//! Request and patch payloads for creating and updating journal entries.

use serde::Deserialize;
use serde_json::Value;

use super::{
    JOURNAL_ENTRY_TAG_MAX_CHARS, JOURNAL_RECORDED_AT_FIELD, JOURNAL_TAGS_FIELD, check_tags,
    check_title, is_valid_recorded_at,
};
use crate::body::{Body, BodyChange};
use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::BoundedString;
use crate::{BlockPatch, JsonMap};

type JournalTagSchema = BoundedString<JOURNAL_ENTRY_TAG_MAX_CHARS>;

const RECORDED_AT_INVALID: &str =
    "recordedAt must be a valid timestamp between years 0001 and 9999";
const READ_AT_MISSING: &str = "a new body is sent with the `updatedAt` the entry was read at";
const BODY_AND_APPEND: &str = "`body` and `appendBody` cannot be sent in the same patch";

/// Request payload for creating a new journal entry.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewJournalEntry {
    /// Editable entry title (at most 300 characters; optional).
    #[schema(max_length = 300)]
    pub title: String,
    /// Chronological timestamp in milliseconds since the Unix epoch; defaults to now.
    pub recorded_at: Option<i64>,
    /// Optional tags (at most 10 unique normalized tags, each up to 40 characters).
    #[schema(value_type = Vec<JournalTagSchema>, max_items = 10, inline)]
    pub tags: Vec<String>,
    /// Optional initial rich-text body document.
    pub body: Option<Body>,
}

/// Validated, normalized creation payload for a journal entry.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedNewJournalEntry {
    /// Normalized title.
    pub title: String,
    /// Validated chronological timestamp.
    pub recorded_at: i64,
    /// Normalized deduplicated tags.
    pub tags: Vec<String>,
    /// Optional initial body.
    pub body: Option<Body>,
}

impl NewJournalEntry {
    /// Validates and normalizes the request, defaulting `recorded_at` to `now_millis`.
    ///
    /// # Errors
    ///
    /// Returns every refused member (`title`, `recordedAt`, `tags`).
    pub fn check_request(self, now_millis: i64) -> Result<ValidatedNewJournalEntry, Refusals> {
        let mut refused = Refusals::new();
        let title = check_title(&mut refused, &self.title);
        let recorded_at = self.recorded_at.unwrap_or(now_millis);
        if !is_valid_recorded_at(recorded_at) {
            refused.refuse("recordedAt", RefusalReason::Invalid, RECORDED_AT_INVALID);
        }
        let tags = check_tags(&mut refused, &self.tags);
        refused.into_result()?;
        Ok(ValidatedNewJournalEntry {
            title,
            recorded_at,
            tags,
            body: self.body,
        })
    }
}

impl ValidatedNewJournalEntry {
    /// Builds the `Block::fields` JSON map for this entry.
    #[must_use]
    pub fn fields(&self) -> JsonMap {
        let mut fields = JsonMap::new();
        fields.insert(
            JOURNAL_RECORDED_AT_FIELD.to_owned(),
            Value::from(self.recorded_at),
        );
        if !self.tags.is_empty() {
            fields.insert(
                JOURNAL_TAGS_FIELD.to_owned(),
                Value::Array(self.tags.iter().cloned().map(Value::String).collect()),
            );
        }
        fields
    }
}

/// Partial update of a journal entry. Absent members leave the entry unchanged.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct JournalEntryPatch {
    /// New title (at most 300 characters).
    #[schema(max_length = 300)]
    pub title: Option<String>,
    /// New chronological timestamp (milliseconds since Unix epoch).
    pub recorded_at: Option<i64>,
    /// Replacement list of tags (empty list clears all tags).
    #[schema(value_type = Option<Vec<JournalTagSchema>>, max_items = 10, inline)]
    pub tags: Option<Vec<String>>,
    /// New whole body (`null` clears it). Requires `readAt`; cannot combine with `appendBody`.
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// Document blocks appended after the current body inside one transaction.
    pub append_body: Option<Body>,
    /// Entry `updatedAt` read by the client; checked against the last body change timestamp.
    pub read_at: Option<i64>,
}

/// Validated, normalized patch for a journal entry.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedJournalEntryPatch {
    /// New title, if changed.
    pub title: Option<String>,
    /// New recorded timestamp, if changed.
    pub recorded_at: Option<i64>,
    /// New normalized tags, if changed.
    pub tags: Option<Vec<String>>,
    /// Whole-body replacement or clear.
    pub body: BodyChange,
    /// Appended body blocks.
    pub append_body: Option<Body>,
    /// Conditional timestamp check.
    pub read_at: Option<i64>,
}

impl JournalEntryPatch {
    /// Validates and normalizes every provided field of this patch.
    ///
    /// # Errors
    ///
    /// Returns every refused member (`title`, `recordedAt`, `tags`, `readAt`, `appendBody`).
    pub fn check_request(self) -> Result<ValidatedJournalEntryPatch, Refusals> {
        let mut refused = Refusals::new();
        if !self.body.is_keep() && self.append_body.is_some() {
            refused.refuse("appendBody", RefusalReason::Invalid, BODY_AND_APPEND);
        }
        if !self.body.is_keep() && self.read_at.is_none() {
            refused.refuse("readAt", RefusalReason::Required, READ_AT_MISSING);
        }
        let title = self
            .title
            .as_deref()
            .map(|raw| check_title(&mut refused, raw));
        if let Some(recorded_at) = self.recorded_at
            && !is_valid_recorded_at(recorded_at)
        {
            refused.refuse("recordedAt", RefusalReason::Invalid, RECORDED_AT_INVALID);
        }
        let tags = self
            .tags
            .as_deref()
            .map(|raw| check_tags(&mut refused, raw));
        refused.into_result()?;
        Ok(ValidatedJournalEntryPatch {
            title,
            recorded_at: self.recorded_at,
            tags,
            body: self.body,
            append_body: self.append_body,
            read_at: self.read_at,
        })
    }
}

impl ValidatedJournalEntryPatch {
    /// Whether this patch replaces, clears, or appends to the entry body.
    #[must_use]
    pub fn has_body_write(&self) -> bool {
        !self.body.is_keep() || self.append_body.is_some()
    }

    /// Converts metadata and whole-body changes into a [`BlockPatch`].
    #[must_use]
    pub fn into_block_patch(self) -> BlockPatch {
        let mut patch = BlockPatch {
            title: self.title,
            body: self.body,
            read_at: self.read_at,
            ..BlockPatch::default()
        };
        if let Some(recorded_at) = self.recorded_at {
            patch.updated_fields.insert(
                JOURNAL_RECORDED_AT_FIELD.to_owned(),
                Value::from(recorded_at),
            );
        }
        if let Some(tags) = self.tags {
            if tags.is_empty() {
                patch.deleted_fields.push(JOURNAL_TAGS_FIELD.to_owned());
            } else {
                patch.updated_fields.insert(
                    JOURNAL_TAGS_FIELD.to_owned(),
                    Value::Array(tags.into_iter().map(Value::String).collect()),
                );
            }
        }
        patch
    }
}
