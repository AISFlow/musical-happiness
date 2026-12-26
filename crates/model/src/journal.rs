//! Journals: chronological multi-entry logbooks for work, lab/research notes, reading
//! logs, and dev logs (`ContainerKind::Journal`, `BlockType::JournalEntry`).

mod write;

pub use write::{
    JournalEntryPatch, NewJournalEntry, ValidatedJournalEntryPatch, ValidatedNewJournalEntry,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization as _;

use crate::body::Body;
use crate::refusal::{RefusalReason, Refusals};
use crate::{Block, JsonMap};

/// Field holding the entry's recorded timestamp (ms since Unix epoch).
pub const JOURNAL_RECORDED_AT_FIELD: &str = "recordedAt";
/// Field holding the entry's normalized tags (JSON array of strings).
pub const JOURNAL_TAGS_FIELD: &str = "tags";
/// Field holding when the entry's body last changed (ms since Unix epoch).
pub const JOURNAL_BODY_UPDATED_AT_FIELD: &str = "bodyUpdatedAt";
/// Maximum Unicode scalar values allowed in a journal entry title.
pub const JOURNAL_ENTRY_TITLE_MAX_CHARS: usize = 300;
/// Maximum number of normalized tags per journal entry.
pub const JOURNAL_ENTRY_MAX_TAGS: usize = 10;
/// Maximum Unicode scalar values allowed in one normalized journal entry tag.
pub const JOURNAL_ENTRY_TAG_MAX_CHARS: usize = 40;
/// Maximum Unicode scalar values of plain text included in a timeline entry preview.
pub const JOURNAL_PREVIEW_TEXT_LENGTH: usize = 240;
/// Default page size for keyset-paginated journal entry listings.
pub const JOURNAL_ENTRIES_DEFAULT_LIMIT: u32 = 50;
/// Maximum page size for keyset-paginated journal entry listings.
pub const JOURNAL_ENTRIES_MAX_LIMIT: u32 = 100;
/// Maximum distinct tags returned by `listJournalTags`.
pub const JOURNAL_TAGS_SUMMARY_MAX: u32 = 200;
/// Maximum live entries a single journal holds at once (trash excluded).
pub const ENTRIES_PER_JOURNAL: u32 = 40_000;

/// The most tags a request may send before they are normalized and deduplicated: room for
/// duplicates that collapse (`#Lab`, `lab`), while a list of millions is refused unread.
const SENT_TAGS_MAX: usize = 4 * JOURNAL_ENTRY_MAX_TAGS;
/// The most bytes of one sent tag before it is normalized: room for 40 characters sent
/// decomposed (a Hangul syllable is three jamo of three bytes until NFC composes it) and
/// for the `#` and whitespace that normalizing drops.
const SENT_TAG_MAX_BYTES: usize = 16 * JOURNAL_ENTRY_TAG_MAX_CHARS;

const TITLE_TOO_LONG: &str = "a journal entry title has at most 300 characters";
const TITLE_CONTROL: &str = "a journal entry title contains forbidden control characters";
const TOO_MANY_TAGS: &str = "at most 10 tags per journal entry";
const TAG_EMPTY: &str = "a tag cannot be empty";
const TAG_TOO_LONG: &str = "a tag has at most 40 characters";
const TAG_CONTROL: &str = "a tag contains forbidden control characters";

/// Whether `millis` falls within UTC years `0001..=9999`, matching PostgreSQL `timestamptz`.
#[must_use]
pub fn is_valid_recorded_at(millis: i64) -> bool {
    jiff::Timestamp::from_millisecond(millis).is_ok_and(|ts| {
        let year = jiff::tz::TimeZone::UTC.to_datetime(ts).year();
        (1..=9999).contains(&year)
    })
}

/// Normalizes a single tag: strips the leading `#` and whitespace (`# #lab` is `lab`),
/// trims, collapses whitespace, NFC-normalizes and lowercases. Normalizing twice gives
/// what normalizing once does, as `is_tags_value` asks of a stored tag.
#[must_use]
pub fn normalize_tag(raw: &str) -> String {
    let trimmed = raw
        .trim_start_matches(|c: char| c == '#' || c.is_whitespace())
        .trim_end();
    trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// Validates and normalizes a tag filter query parameter.
///
/// # Errors
///
/// Returns a refusal if the tag contains control characters, is empty, or exceeds 40 chars.
pub fn check_journal_tag_filter(raw: &str) -> Result<String, Refusals> {
    let mut refused = Refusals::new();
    let tag = normalize_tag(raw);
    if raw.chars().any(char::is_control) {
        refused.refuse("tag", RefusalReason::InvalidCharacters, TAG_CONTROL);
    } else if tag.is_empty() {
        refused.refuse("tag", RefusalReason::Required, TAG_EMPTY);
    } else if tag.chars().count() > JOURNAL_ENTRY_TAG_MAX_CHARS {
        refused.refuse("tag", RefusalReason::TooLong, TAG_TOO_LONG);
    }
    refused.into_result()?;
    Ok(tag)
}

fn check_title(refused: &mut Refusals, raw: &str) -> String {
    let normalized: String = raw.nfc().collect();
    if normalized.chars().any(char::is_control) {
        refused.refuse("title", RefusalReason::InvalidCharacters, TITLE_CONTROL);
    } else if normalized.chars().count() > JOURNAL_ENTRY_TITLE_MAX_CHARS {
        refused.refuse("title", RefusalReason::TooLong, TITLE_TOO_LONG);
    }
    normalized
}

/// The tags of a request, normalized and deduplicated; a list longer than [`SENT_TAGS_MAX`]
/// is refused before any of it is read, so that the work stays bounded by the limit.
fn check_tags(refused: &mut Refusals, raw: &[String]) -> Vec<String> {
    if raw.len() > SENT_TAGS_MAX {
        refused.refuse("tags", RefusalReason::TooLong, TOO_MANY_TAGS);
        return Vec::new();
    }
    let mut normalized = Vec::with_capacity(raw.len().min(JOURNAL_ENTRY_MAX_TAGS));
    for (index, item) in raw.iter().enumerate() {
        let pointer = format!("/tags/{index}");
        if item.len() > SENT_TAG_MAX_BYTES {
            refused.refuse_at(&pointer, RefusalReason::TooLong, TAG_TOO_LONG);
            continue;
        }
        if item.chars().any(char::is_control) {
            refused.refuse_at(&pointer, RefusalReason::InvalidCharacters, TAG_CONTROL);
            continue;
        }
        let tag = normalize_tag(item);
        if tag.is_empty() {
            refused.refuse_at(&pointer, RefusalReason::Invalid, TAG_EMPTY);
            continue;
        }
        if tag.chars().count() > JOURNAL_ENTRY_TAG_MAX_CHARS {
            refused.refuse_at(&pointer, RefusalReason::TooLong, TAG_TOO_LONG);
            continue;
        }
        if !normalized.contains(&tag) {
            normalized.push(tag);
        }
    }
    if normalized.len() > JOURNAL_ENTRY_MAX_TAGS {
        refused.refuse("tags", RefusalReason::TooLong, TOO_MANY_TAGS);
    }
    normalized
}

/// Whether `field` in `fields` is a valid `recordedAt` timestamp in `Block::fields`.
pub(crate) fn is_recorded_at_field(fields: &JsonMap, field: &str) -> bool {
    fields
        .0
        .get(field)
        .and_then(Value::as_i64)
        .is_some_and(is_valid_recorded_at)
}

/// Whether `field` in `fields` is a valid normalized `tags` array in `Block::fields`.
pub(crate) fn is_tags_field(fields: &JsonMap, field: &str) -> bool {
    fields.0.get(field).is_some_and(is_tags_value)
}

/// Whether `value` is a valid normalized `tags` array in `Block::fields`.
fn is_tags_value(value: &Value) -> bool {
    let Some(items) = value.as_array() else {
        return false;
    };
    if items.len() > JOURNAL_ENTRY_MAX_TAGS {
        return false;
    }
    let mut seen = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return false;
        };
        if text.is_empty()
            || text.chars().count() > JOURNAL_ENTRY_TAG_MAX_CHARS
            || text.chars().any(char::is_control)
            || normalize_tag(text) != text
            || seen.contains(&text)
        {
            return false;
        }
        seen.push(text);
    }
    true
}

/// Extracts `recordedAt` from a journal entry block (falling back to `created_at`).
#[must_use]
pub fn journal_entry_recorded_at(block: &Block) -> i64 {
    block
        .fields
        .0
        .get(JOURNAL_RECORDED_AT_FIELD)
        .and_then(Value::as_i64)
        .unwrap_or(block.created_at)
}

/// Extracts normalized tags from a journal entry block.
#[must_use]
pub fn journal_entry_tags(block: &Block) -> Vec<String> {
    block
        .fields
        .0
        .get(JOURNAL_TAGS_FIELD)
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

/// Extracts when a journal entry's body last changed (for conflict-free metadata patches).
#[must_use]
pub fn journal_entry_body_updated_at(block: &Block) -> i64 {
    block
        .fields
        .0
        .get(JOURNAL_BODY_UPDATED_AT_FIELD)
        .and_then(Value::as_i64)
        .unwrap_or(if block.body.is_some() {
            block.updated_at
        } else {
            block.created_at
        })
}

/// A full journal entry with its collaborative rich-text body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    /// Entry block identifier (also its collaborative Yjs document room ID).
    pub id: String,
    /// Owning journal container identifier.
    pub journal_id: String,
    /// Editable entry title (up to 300 characters; empty if untitled).
    pub title: String,
    /// Chronological timestamp of the entry in milliseconds since the Unix epoch.
    pub recorded_at: i64,
    /// Normalized tags on this entry (at most 10 tags, each up to 40 characters).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Rich-text document body; `null` when empty.
    pub body: Option<Body>,
    /// Body rendered as Markdown when requested with `format=markdown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub body_markdown: Option<String>,
    /// Whether the body holds blocks Markdown cannot round-trip (only with `format=markdown`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub has_complex_blocks: Option<bool>,
    /// Author user identifier (cleared on public shared links).
    pub created_by: String,
    /// Last modifier user identifier (cleared on public shared links).
    pub modified_by: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification timestamp in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

impl JournalEntry {
    /// Clears user identifiers for anonymous public-link readers.
    pub fn hide_people(&mut self) {
        self.created_by.clear();
        self.modified_by.clear();
    }
}

impl From<Block> for JournalEntry {
    fn from(block: Block) -> Self {
        let recorded_at = journal_entry_recorded_at(&block);
        let tags = journal_entry_tags(&block);
        Self {
            id: block.id,
            journal_id: block.container_id,
            title: block.title,
            recorded_at,
            tags,
            body: block.body,
            body_markdown: None,
            has_complex_blocks: None,
            created_by: block.created_by,
            modified_by: block.modified_by,
            created_at: block.created_at,
            updated_at: block.updated_at,
        }
    }
}

/// A compact journal entry row returned in the reverse-chronological timeline feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntrySummary {
    /// Entry block identifier.
    pub id: String,
    /// Owning journal container identifier.
    pub journal_id: String,
    /// Editable entry title (empty if untitled).
    pub title: String,
    /// Chronological timestamp of the entry in milliseconds since the Unix epoch.
    pub recorded_at: i64,
    /// Normalized tags on this entry.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Truncated plain-text excerpt of the entry body (up to 240 characters).
    pub preview_text: String,
    /// Total task checkboxes in the entry body.
    pub tasks_total: u32,
    /// Completed task checkboxes in the entry body.
    pub tasks_done: u32,
    /// Whether the entry has a non-empty body document.
    pub has_body: bool,
    /// Number of immutable SHA-256 ELN revision seals recorded on this entry.
    pub seal_count: u32,
    /// Author user identifier (cleared on public shared links).
    pub created_by: String,
    /// Last modifier user identifier (cleared on public shared links).
    pub modified_by: String,
    /// Creation timestamp in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification timestamp in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

impl JournalEntrySummary {
    /// Clears user identifiers for anonymous public-link readers.
    pub fn hide_people(&mut self) {
        self.created_by.clear();
        self.modified_by.clear();
    }
}

/// One keyset-paginated page of journal entries ordered by `(recordedAt DESC, id DESC)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntriesPage {
    /// Entries on this page, newest `recordedAt` first.
    pub entries: Vec<JournalEntrySummary>,
    /// Keyset cursor timestamp (`beforeRecordedAt`) for fetching the next page, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub next_before_recorded_at: Option<i64>,
    /// Keyset cursor identifier (`beforeId`) for fetching the next page, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub next_before_id: Option<String>,
    /// Whether more older entries exist beyond this page.
    pub has_more: bool,
}

/// One tag used in a journal with its live entry count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JournalTagCount {
    /// Normalized tag name.
    pub tag: String,
    /// Number of live entries in the journal carrying this tag.
    pub count: u32,
}

/// A deleted journal entry sitting in the journal's trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeletedJournalEntry {
    /// Entry identifier.
    pub id: String,
    /// Entry title as it was when deleted.
    pub title: String,
    /// Recorded timestamp in milliseconds since the Unix epoch.
    pub recorded_at: i64,
    /// Normalized tags as they were when deleted.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Deletion timestamp in milliseconds since the Unix epoch.
    pub deleted_at: i64,
    /// User who deleted the entry; empty if that account is gone.
    pub deleted_by: String,
}

/// Filter and keyset cursor for listing journal entries.
#[derive(Debug, Clone, Copy, Default)]
pub struct JournalEntryFilter<'a> {
    /// Exclusive upper-bound timestamp of the `(recorded_at, id)` keyset cursor.
    pub before_recorded_at: Option<i64>,
    /// Exclusive upper-bound identifier of the `(recorded_at, id)` keyset cursor.
    pub before_id: Option<&'a str>,
    /// Maximum entries to return (clamped to `1..=100`).
    pub limit: u32,
    /// Inclusive lower bound on `recorded_at` (ms since Unix epoch).
    pub from: Option<i64>,
    /// Inclusive upper bound on `recorded_at` (ms since Unix epoch).
    pub to: Option<i64>,
    /// Optional normalized tag filter.
    pub tag: Option<&'a str>,
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
