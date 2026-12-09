//! What a list of the trash says about a thing in it.

use serde::{Deserialize, Serialize};

use crate::ContainerKind;
use crate::dav::DavNodeKind;

/// A card or a board in the trash, with as much as it takes to decide whether to bring
/// it back (`batchRestoreCards`, `restoreContainer`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeletedItem {
    /// The identifier of the card or the board.
    pub id: String,
    /// Its title when it was deleted.
    pub title: String,
    /// When it was deleted, in milliseconds since the Unix epoch.
    pub deleted_at: i64,
    /// The identifier of who deleted it, who may no longer exist; empty if not known.
    pub deleted_by: String,
    /// For a board, its kind: the trash of boards lists boards and wikis together. Left
    /// out for a card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ContainerKind>,
}

/// A top-level soft-deleted WebDAV file or folder in Trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeletedDavItem {
    /// Node identifier in `dav_nodes`.
    pub id: String,
    /// Node filename (UTF-8 NFC).
    pub name: String,
    /// Resource or collection.
    pub kind: DavNodeKind,
    /// Total logical bytes held by this node and its descendants from the same deletion.
    pub size: i64,
    /// Number of descendants deleted together with this node (`0` for files or empty folders).
    pub below: u64,
    /// When it was deleted, in milliseconds since the Unix epoch.
    pub deleted_at: i64,
    /// Identifier of who deleted it; empty if unknown.
    pub deleted_by: String,
    /// Whether its parent folder is currently also in Trash (restore the parent first).
    pub parent_deleted: bool,
}

/// Summary returned after emptying workspace Trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmptyTrashResult {
    /// Permanently deleted boards, wikis, courses, diaries, and trips.
    pub purged_containers: u64,
    /// Permanently deleted cards, pages, units, and entries.
    pub purged_blocks: u64,
    /// Permanently deleted WebDAV file/folder nodes.
    pub purged_files: u64,
}
