//! Row types, outcomes, and decoders for synced block persistence.

use fvoci_model::synced_block::{SYNCED_BLOCK_USAGES_MAX, SyncedBlockUsage};
use fvoci_model::{Body, ContainerKind};
use serde_json::Value;

use crate::blocks::block_type_column;
use crate::db::{Id, Row, Scope};
use crate::error::StoreError;

/// The columns [`decode_synced_block`] reads, in its order.
pub(super) const SYNCED_BLOCK_COLUMNS: &str = "id, workspace_id, source_container_id, title, \
     body_json, version, created_by, created_at, updated_at";

/// A stored synced block with the blocks that embed it.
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
    /// The body; `None` when the synced block is empty.
    pub body_json: Option<Body>,
    /// Monotonically increasing optimistic concurrency version (`>= 1`).
    pub version: i64,
    /// User who originally created the synced block (empty if anonymized).
    pub created_by: String,
    /// Creation timestamp (epoch milliseconds).
    pub created_at: i64,
    /// Last update timestamp (epoch milliseconds).
    pub updated_at: i64,
    /// The blocks, not in the trash, whose bodies embed it: at most
    /// [`SYNCED_BLOCK_USAGES_MAX`], those that began to embed it last first.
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
    /// The body (no nested `syncedBlock` node); `None` for an empty one.
    pub body_json: Option<&'a Body>,
    /// Creator user ID.
    pub created_by: &'a str,
}

/// Outcome of [`crate::Store::create_synced_block`].
#[derive(Debug, Clone, PartialEq)]
pub enum CreateSyncedBlockOutcome {
    /// Synced block persisted.
    Created(Box<StoredSyncedBlock>),
    /// Workspace already holds the maximum number of synced blocks.
    LimitReached,
    /// The creator already made their share of the workspace's synced blocks
    /// ([`fvoci_model::synced_block::SYNCED_BLOCKS_PER_CREATOR`]).
    ShareReached,
    /// Source container was not found in the workspace or is a diary.
    SourceNotFound,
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

/// The blocks of the synced block's workspace, not in the trash nor in a diary, whose
/// bodies embed `synced_block_id`.
pub(super) async fn load_usages(
    scope: &mut Scope<'_>,
    synced_block_id: &str,
) -> Result<Vec<SyncedBlockUsage>, StoreError> {
    let mut sql = scope.sql(
        "SELECT c.id, c.kind, c.title, b.id, b.type, b.title, u.embedded_at \
         FROM synced_block_usages AS u \
         JOIN synced_blocks AS sb ON sb.org_id = u.org_id AND sb.id = u.synced_block_id \
         JOIN blocks AS b ON b.org_id = u.org_id AND b.id = u.block_id \
         JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id \
         WHERE c.workspace_id = sb.workspace_id AND c.kind <> 'diary' AND u.synced_block_id = ",
    );
    sql.bind(Id(synced_block_id)).push_bind(
        " ORDER BY u.embedded_at DESC, u.block_id ASC LIMIT ",
        i64::try_from(SYNCED_BLOCK_USAGES_MAX).unwrap_or(i64::MAX),
    );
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

/// Decodes a row of [`SYNCED_BLOCK_COLUMNS`].
pub(super) fn decode_synced_block(
    row: &Row,
    usages: Vec<SyncedBlockUsage>,
) -> Result<StoredSyncedBlock, StoreError> {
    Ok(StoredSyncedBlock {
        id: row.id(0)?,
        workspace_id: row.id(1)?,
        source_container_id: row.id(2)?,
        title: row.text(3)?,
        body_json: match row.json(4, "synced_blocks.body_json")? {
            Value::Null => None,
            document => Some(Body::from_stored(document)),
        },
        version: row.int(5)?,
        created_by: row.opt_id(6)?.unwrap_or_default(),
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
        usages,
    })
}
