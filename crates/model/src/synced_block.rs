//! Synced blocks: content that the cards, pages and units of one workspace embed, owned
//! by a container whose permissions govern who reads and edits it (never a diary).

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::{BlockType, Body, BodyChange, ContainerKind};

/// How many synced blocks a workspace holds at most. One that no body embeds and that
/// nobody has written for an hour is not counted, and goes when a new one needs its place.
/// A container that comes back from the trash brings its own back even past it.
pub const SYNCED_BLOCKS_PER_WORKSPACE: usize = 200;

/// How many of the [`SYNCED_BLOCKS_PER_WORKSPACE`] of a workspace one member makes at
/// most, so that one member cannot fill it for everybody else.
pub const SYNCED_BLOCKS_PER_CREATOR: usize = 50;

/// How many characters (Unicode scalar values) a synced block's title has at most.
pub const SYNCED_BLOCK_TITLE_MAX_CHARS: usize = 120;

/// How many bytes a synced block's body has at most, as JSON.
pub const SYNCED_BLOCK_BODY_MAX_BYTES: usize = 512 * 1024;

/// How many of the blocks that embed a synced block are listed with it at most.
pub const SYNCED_BLOCK_USAGES_MAX: usize = 200;

/// Validation error for a synced block create or update request.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyncedBlockError {
    /// Title exceeds [`SYNCED_BLOCK_TITLE_MAX_CHARS`].
    #[error("synced block title exceeds {SYNCED_BLOCK_TITLE_MAX_CHARS} characters")]
    TitleTooLong,
    /// The title contains U+0000.
    #[error("synced block text holds the character U+0000")]
    NulInText,
    /// Serialized `body_json` exceeds [`SYNCED_BLOCK_BODY_MAX_BYTES`].
    #[error("synced block body exceeds {SYNCED_BLOCK_BODY_MAX_BYTES} bytes")]
    BodyTooLarge,
    /// The body embeds another `syncedBlock` node, which would risk recursion.
    #[error("synced blocks cannot be nested inside another synced block")]
    NestedSyncedBlock,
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
    /// When the host block's body began to embed the synced block, in milliseconds
    /// since the Unix epoch.
    pub updated_at: i64,
}

/// A synced block returned to an authorized reader.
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
    /// The rich-text body of the synced block; `null` when it is empty.
    pub body_json: Option<Body>,
    /// The cards, pages and units whose bodies embed this synced block, those the caller
    /// may read, at most [`SYNCED_BLOCK_USAGES_MAX`]. Put down by the server from every
    /// write of a body: a block in the trash is not listed.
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateSyncedBlockRequest {
    /// Container that owns this synced block and governs its view/edit permissions.
    pub source_container_id: String,
    /// Optional short label (`<= 120` chars).
    #[serde(default)]
    pub title: String,
    /// The initial body (no nested `syncedBlock` node); left out, `null` or an empty
    /// document makes an empty synced block.
    #[serde(default, deserialize_with = "optional_body")]
    #[schema(value_type = Option<Body>)]
    pub body_json: Option<Body>,
}

/// Request payload to update a synced block's content with optimistic concurrency.
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateSyncedBlockRequest {
    /// Optional replacement title (`<= 120` chars). Omit to keep the current title.
    #[serde(default)]
    pub title: Option<String>,
    /// The new body (no nested `syncedBlock` node): left out keeps the body, `null` or
    /// an empty document empties it.
    #[serde(default)]
    #[schema(value_type = Option<Body>)]
    pub body_json: BodyChange,
    /// Version the caller last read; mismatch fails with `409 version_conflict`.
    pub expected_version: i64,
}

/// Reads a body that may be absent: `null` and an empty document are no body.
fn optional_body<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Body>, D::Error> {
    Body::parse(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
}

/// Validates a synced block's title, body size and recursion invariant.
///
/// # Errors
///
/// Returns [`SyncedBlockError`] if any bound or invariant is violated.
pub fn validate_synced_block_content(
    title: &str,
    body_json: Option<&Body>,
) -> Result<(), SyncedBlockError> {
    if title.contains('\0') {
        return Err(SyncedBlockError::NulInText);
    }
    if title.chars().count() > SYNCED_BLOCK_TITLE_MAX_CHARS {
        return Err(SyncedBlockError::TitleTooLong);
    }
    let Some(body_json) = body_json else {
        return Ok(());
    };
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
