//! Bi-directional synced blocks shared across wiki pages, board cards, and course units
//! within a single workspace (never diaries).

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{BlockType, Body, ContainerKind};

/// Maximum number of synced blocks allowed per workspace.
pub const SYNCED_BLOCKS_PER_WORKSPACE: usize = 200;

/// Maximum UTF-16/character length of a synced block title.
pub const SYNCED_BLOCK_TITLE_MAX_CHARS: usize = 120;

/// Maximum serialized JSON byte size of a synced block's `body_json`.
pub const SYNCED_BLOCK_BODY_MAX_BYTES: usize = 512 * 1024;

/// Maximum UTF-16/character length of a synced block's cached `body_markdown`.
pub const SYNCED_BLOCK_MARKDOWN_MAX_CHARS: usize = 120_000;

/// Maximum number of usage links tracked on a single synced block.
pub const SYNCED_BLOCK_USAGES_MAX: usize = 200;

/// Validation error for a synced block create or update request.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyncedBlockError {
    /// Title exceeds [`SYNCED_BLOCK_TITLE_MAX_CHARS`].
    #[error("synced block title exceeds {SYNCED_BLOCK_TITLE_MAX_CHARS} characters")]
    TitleTooLong,
    /// A text field contains U+0000.
    #[error("synced block text holds the character U+0000")]
    NulInText,
    /// Serialized `body_json` exceeds [`SYNCED_BLOCK_BODY_MAX_BYTES`].
    #[error("synced block body exceeds {SYNCED_BLOCK_BODY_MAX_BYTES} bytes")]
    BodyTooLarge,
    /// The body embeds another `syncedBlock` node, which would risk recursion.
    #[error("synced blocks cannot be nested inside another synced block")]
    NestedSyncedBlock,
    /// `body_markdown` exceeds [`SYNCED_BLOCK_MARKDOWN_MAX_CHARS`].
    #[error("synced block markdown exceeds {SYNCED_BLOCK_MARKDOWN_MAX_CHARS} characters")]
    MarkdownTooLong,
    /// Optimistic concurrency version must be at least 1.
    #[error("expectedVersion must be at least 1")]
    InvalidExpectedVersion,
}

/// One readable host location embedding a synced block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncedBlockUsage {
    /// Container (wiki, board, or course) holding the host block.
    pub container_id: String,
    /// Kind of host container (never `diary`).
    pub container_kind: ContainerKind,
    /// Display title of the host container.
    pub container_title: String,
    /// Host block (page, card, or unit) embedding the synced block.
    pub block_id: String,
    /// Type of the host block (`page`, `card`, or `unit`).
    pub block_type: BlockType,
    /// Display title of the host block.
    pub block_title: String,
    /// Last updated timestamp in milliseconds since Unix epoch.
    pub updated_at: i64,
}

/// A bi-directional synced block returned to an authorized reader.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncedBlockView {
    /// Synced block `UUIDv7` identifier.
    pub id: String,
    /// Owning workspace `UUIDv7` identifier.
    pub workspace_id: String,
    /// Owning container whose permissions govern reading and editing this synced block.
    pub source_container_id: String,
    /// Short label for the synced block (`<= 120` chars).
    pub title: String,
    /// Whether the caller holds `Edit` permission on `source_container_id`.
    pub can_edit: bool,
    /// Monotonically increasing optimistic-concurrency version (starts at 1).
    pub version: i64,
    /// Canonical rich-text document body of the synced block.
    pub body_json: Body,
    /// Cached plain Markdown rendering of the synced block.
    pub body_markdown: String,
    /// Host blocks embedding this synced block that the caller is permitted to read.
    pub usages: Vec<SyncedBlockUsage>,
    /// User who originally created the synced block (empty if account was erased).
    pub created_by: String,
    /// Creation timestamp in milliseconds since Unix epoch.
    pub created_at: i64,
    /// Last modification timestamp in milliseconds since Unix epoch.
    pub updated_at: i64,
}

/// Request payload to create a new synced block owned by `sourceContainerId`.
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateSyncedBlockRequest {
    /// Container that owns this synced block and governs its view/edit permissions.
    pub source_container_id: String,
    /// Optional short label (`<= 120` chars).
    #[serde(default)]
    pub title: String,
    /// Initial rich-text document body (must not contain nested `syncedBlock` nodes).
    pub body_json: Body,
    /// Optional Markdown representation (`<= 120,000` chars).
    #[serde(default)]
    pub body_markdown: String,
    /// Optional initial host block inside `sourceContainerId` to record in `usages`.
    #[serde(default)]
    pub block_id: Option<String>,
}

/// Request payload to update a synced block's content with optimistic concurrency.
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSyncedBlockRequest {
    /// Optional replacement title (`<= 120` chars). Omit to keep the current title.
    #[serde(default)]
    pub title: Option<String>,
    /// Replacement rich-text document body (must not contain nested `syncedBlock` nodes).
    pub body_json: Body,
    /// Optional replacement Markdown representation (`<= 120,000` chars).
    #[serde(default)]
    pub body_markdown: String,
    /// Version the caller last read; mismatch fails with `409 version_conflict`.
    pub expected_version: i64,
}

/// Request payload to attach a synced block usage to a host block.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachSyncedBlockUsageRequest {
    /// Host container (wiki, board, or course — never diary) containing `blockId`.
    pub container_id: String,
    /// Host block (page, card, or unit) embedding this synced block.
    pub block_id: String,
}

/// Validates a synced block's title, body size, recursion invariant, and Markdown length.
///
/// # Errors
///
/// Returns [`SyncedBlockError`] if any bound or invariant is violated.
pub fn validate_synced_block_content(
    title: &str,
    body_json: &Body,
    body_markdown: &str,
) -> Result<(), SyncedBlockError> {
    if title.contains('\0') || body_markdown.contains('\0') {
        return Err(SyncedBlockError::NulInText);
    }
    if title.chars().count() > SYNCED_BLOCK_TITLE_MAX_CHARS {
        return Err(SyncedBlockError::TitleTooLong);
    }
    if body_markdown.chars().count() > SYNCED_BLOCK_MARKDOWN_MAX_CHARS {
        return Err(SyncedBlockError::MarkdownTooLong);
    }
    if body_json.has_synced_blocks() {
        return Err(SyncedBlockError::NestedSyncedBlock);
    }
    let body_bytes =
        serde_json::to_vec(body_json.document()).map_or(usize::MAX, |bytes| bytes.len());
    if body_bytes > SYNCED_BLOCK_BODY_MAX_BYTES {
        return Err(SyncedBlockError::BodyTooLarge);
    }
    Ok(())
}
