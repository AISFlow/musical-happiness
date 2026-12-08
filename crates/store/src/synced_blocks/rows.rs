//! Row types, outcomes, and decoders for synced block persistence.

use fvoci_model::synced_block::SyncedBlockUsage;
use fvoci_model::{Body, ContainerKind};

use crate::blocks::block_type_column;
use crate::db::{Id, Row, Scope};
use crate::error::StoreError;

/// A persisted synced block together with all current non-deleted host usages.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSyncedBlock {
    /// Unique synced block identifier.
    pub id: String,
    /// Workspace that owns this synced block.
    pub workspace_id: String,
    /// Owning container (board, wiki, or course; never a diary).
    pub source_container_id: String,
    /// Optional human-readable label (at most 120 characters).
    pub title: String,
    /// Canonical validated ProseMirror/TipTap body document.
    pub body_json: Body,
    /// Plain-text / Markdown projection for search and previews.
    pub body_markdown: String,
    /// Monotonically increasing optimistic concurrency version (`>= 1`).
    pub version: i64,
    /// User who originally created the synced block (empty if anonymized).
    pub created_by: String,
    /// Creation timestamp (epoch milliseconds).
    pub created_at: i64,
    /// Last update timestamp (epoch milliseconds).
    pub updated_at: i64,
    /// All active host block usages referencing this synced block.
    pub usages: Vec<SyncedBlockUsage>,
}

/// Parameters for creating a new synced block.
#[derive(Debug, Clone, Copy)]
pub struct NewSyncedBlock<'a> {
    /// Pre-generated UUID identifier for the new synced block.
    pub id: &'a str,
    /// Workspace that will own the synced block.
    pub workspace_id: &'a str,
    /// Owning container inside `workspace_id` (never a diary).
    pub source_container_id: &'a str,
    /// Optional short label (`<= 120` chars).
    pub title: &'a str,
    /// Canonical body document (must not contain nested `syncedBlock` nodes).
    pub body_json: &'a Body,
    /// Markdown/plain projection of `body_json`.
    pub body_markdown: &'a str,
    /// Optional host block inside `source_container_id` to record as the initial usage.
    pub initial_block_id: Option<&'a str>,
    /// Creator user ID.
    pub created_by: &'a str,
}

/// Outcome of [`crate::Store::create_synced_block`].
#[derive(Debug, Clone, PartialEq)]
pub enum CreateSyncedBlockOutcome {
    /// Synced block persisted (with optional initial usage).
    Created(Box<StoredSyncedBlock>),
    /// Workspace already holds the maximum number of synced blocks.
    LimitReached,
    /// Source container was not found in the workspace or is a diary.
    SourceNotFound,
    /// Optional initial host block was not found in `source_container_id` or cannot host synced blocks.
    BlockNotFound,
}

/// Outcome of [`crate::Store::update_synced_block`].
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateSyncedBlockOutcome {
    /// Row updated and version incremented.
    Updated(Box<StoredSyncedBlock>),
    /// `expected_version` did not match the stored row's version.
    VersionConflict {
        /// The current stored version.
        current_version: i64,
    },
    /// No synced block with this ID exists in the workspace.
    NotFound,
}

/// Outcome of [`crate::Store::attach_synced_block_usage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachUsageOutcome {
    /// Usage recorded or refreshed.
    Attached {
        /// Owning container of the synced block (for real-time broadcast filtering).
        source_container_id: String,
        /// Current version of the synced block.
        version: i64,
    },
    /// Synced block does not exist in the workspace.
    SyncedBlockNotFound,
    /// Target container or block is missing, a diary, or not a card/page/unit.
    TargetNotFound,
    /// Synced block already reached the maximum number of usages.
    LimitReached,
}

/// Metadata for a single usage lookup before detaching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredUsageTarget {
    /// Source container owning the synced block.
    pub source_container_id: String,
    /// Container holding the host block, if the usage row exists.
    pub usage_container_id: Option<String>,
    /// Current version of the synced block.
    pub version: i64,
}

pub(super) async fn load_usages(
    scope: &mut Scope<'_>,
    synced_block_id: &str,
) -> Result<Vec<SyncedBlockUsage>, StoreError> {
    let mut sql = scope.sql(
        "SELECT u.container_id, c.kind, c.title, u.block_id, b.type, b.title, u.updated_at \
         FROM synced_block_usages AS u \
         JOIN containers AS c ON c.org_id = u.org_id AND c.id = u.container_id \
         JOIN blocks AS b ON b.org_id = u.org_id AND b.id = u.block_id \
         WHERE u.synced_block_id = ",
    );
    sql.bind(Id(synced_block_id))
        .push(" ORDER BY u.updated_at DESC, u.block_id ASC");
    let rows = scope.fetch_all(sql).await?;
    let mut usages = Vec::with_capacity(rows.len());
    for row in rows {
        let kind_str = row.text(1)?;
        let container_kind =
            kind_str
                .parse::<ContainerKind>()
                .map_err(|error| StoreError::Corrupt {
                    column: "containers.kind",
                    reason: error.to_string(),
                })?;
        usages.push(SyncedBlockUsage {
            container_id: row.id(0)?,
            container_kind,
            container_title: row.text(2)?,
            block_id: row.id(3)?,
            block_type: block_type_column(&row, 4, "blocks.type")?,
            block_title: row.text(5)?,
            updated_at: row.time(6)?,
        });
    }
    Ok(usages)
}

pub(super) fn decode_synced_block(
    row: &Row,
    usages: Vec<SyncedBlockUsage>,
) -> Result<StoredSyncedBlock, StoreError> {
    let raw_body = row.json(4, "synced_blocks.body_json")?;
    Ok(StoredSyncedBlock {
        id: row.id(0)?,
        workspace_id: row.id(1)?,
        source_container_id: row.id(2)?,
        title: row.text(3)?,
        body_json: Body::from_stored(raw_body),
        body_markdown: row.text(5)?,
        version: row.int(6)?,
        created_by: row.id(7)?,
        created_at: row.time(8)?,
        updated_at: row.time(9)?,
        usages,
    })
}
