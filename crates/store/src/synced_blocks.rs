//! Synced blocks of a workspace (`synced_blocks`) and the blocks whose bodies embed
//! them (`synced_block_usages`).
//!
//! Which blocks embed a synced block follows from their bodies alone: it is put down
//! again with every write of a body ([`refresh_usages`], from
//! [`crate::block_derived::refresh`]), as `body_links` is. A row stays while its block is
//! in the trash, so a synced block that only a block in the trash embeds is still in use,
//! and goes when the block is gone for good. A synced block goes into the trash with the
//! container that owns it, with the blocks that embedded it, and comes back with it
//! (`trash.rs`).

mod rows;
mod trash;

use std::collections::BTreeSet;

use fvoci_model::synced_block::SYNCED_BLOCKS_PER_WORKSPACE;
use fvoci_model::{Block, Body, BodyChange};

pub use self::rows::{
    CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock, UpdateSyncedBlockOutcome,
};
use self::rows::{SYNCED_BLOCK_COLUMNS, decode_synced_block, load_usages};
pub(crate) use self::trash::{KeptSyncedBlocks, bring_back, keep_for_trash};
use crate::Store;
use crate::block_derived::Refreshing;
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, SqlFragment, Time};
use crate::error::StoreError;

/// How long a synced block that no body embeds is kept from the place of a new one, in
/// milliseconds: the body that is to embed one just made is written after it.
const UNUSED_GRACE_MILLIS: i64 = 60 * 60 * 1000;

impl Store {
    /// Creates a synced block in `new.workspace_id`. The workspace holds at most
    /// [`SYNCED_BLOCKS_PER_WORKSPACE`]: at that many, those that no body embeds and
    /// that nobody wrote for an hour go first, and if none does the workspace is full.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn create_synced_block(
        &self,
        new: NewSyncedBlock<'_>,
    ) -> Result<CreateSyncedBlockOutcome, StoreError> {
        self.transaction(async |scope| {
            // Held against another creation in the workspace, which counts after this.
            let ws_lock =
                scope.row_lock(LockRank::Workspace, new.workspace_id, RowLock::NoKeyUpdate);
            let mut lock_ws = scope.sql("SELECT 1 FROM workspaces WHERE id = ");
            lock_ws.bind(Id(new.workspace_id)).push_lock(ws_lock);
            if scope.fetch_optional(lock_ws).await?.is_none() {
                return Ok(CreateSyncedBlockOutcome::SourceNotFound);
            }
            if !is_syncable_container(scope, new.workspace_id, new.source_container_id).await? {
                return Ok(CreateSyncedBlockOutcome::SourceNotFound);
            }
            let now = scope.now_millis();
            if count_in_workspace(scope, new.workspace_id).await? >= SYNCED_BLOCKS_PER_WORKSPACE {
                remove_unused(scope, new.workspace_id, now - UNUSED_GRACE_MILLIS).await?;
                if count_in_workspace(scope, new.workspace_id).await? >= SYNCED_BLOCKS_PER_WORKSPACE
                {
                    return Ok(CreateSyncedBlockOutcome::LimitReached);
                }
            }
            let mut insert = scope.sql(
                "INSERT INTO synced_blocks (id, workspace_id, source_container_id, title, \
                 body_json, version, created_by, created_at, updated_at) VALUES (",
            );
            insert
                .bind(Id(new.id))
                .push_bind(", ", Id(new.workspace_id))
                .push_bind(", ", Id(new.source_container_id))
                .push_bind(", ", new.title)
                .push_bind(", ", Param::opt_jsonb(new.body_json.map(Body::document))?)
                .push(", 1")
                .push_bind(", ", OptId(new.created_by))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(insert).await?;
            Ok(CreateSyncedBlockOutcome::Created(Box::new(
                StoredSyncedBlock {
                    id: new.id.to_owned(),
                    workspace_id: new.workspace_id.to_owned(),
                    source_container_id: new.source_container_id.to_owned(),
                    title: new.title.to_owned(),
                    body_json: new.body_json.cloned(),
                    version: 1,
                    created_by: new.created_by.to_owned(),
                    created_at: now,
                    updated_at: now,
                    usages: Vec::new(),
                },
            )))
        })
        .await
    }

    /// Reads one synced block of `workspace_id` with the blocks that embed it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn get_synced_block(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
    ) -> Result<Option<StoredSyncedBlock>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                SYNCED_BLOCK_COLUMNS,
                " FROM synced_blocks WHERE id = ",
            ]);
            sql.bind(Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let usages = load_usages(scope, synced_block_id).await?;
            Ok(Some(decode_synced_block(&row, usages)?))
        })
        .await
    }

    /// Updates a synced block when its stored version equals `expected_version`, in one
    /// statement: of two writers that read the same version, the second is refused.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn update_synced_block(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
        title: Option<&str>,
        body: &BodyChange,
        expected_version: i64,
    ) -> Result<UpdateSyncedBlockOutcome, StoreError> {
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql("UPDATE synced_blocks SET version = version + 1");
            if let Some(title) = title {
                sql.push_bind(", title = ", title);
            }
            match body {
                BodyChange::Keep => {}
                BodyChange::Clear => {
                    sql.push(", body_json = NULL");
                }
                BodyChange::Set(body) => {
                    sql.push_bind(", body_json = ", Param::jsonb(body.document())?);
                }
            }
            sql.push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND version = ", expected_version)
                .push([" RETURNING ", SYNCED_BLOCK_COLUMNS]);
            if let Some(row) = scope.fetch_optional(sql).await? {
                let usages = load_usages(scope, synced_block_id).await?;
                return Ok(UpdateSyncedBlockOutcome::Updated(Box::new(
                    decode_synced_block(&row, usages)?,
                )));
            }
            let mut check = scope.sql("SELECT version FROM synced_blocks WHERE id = ");
            check
                .bind(Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            match scope.first::<i64>(check).await? {
                Some(current_version) => {
                    Ok(UpdateSyncedBlockOutcome::VersionConflict { current_version })
                }
                None => Ok(UpdateSyncedBlockOutcome::NotFound),
            }
        })
        .await
    }

    /// Deletes a synced block with the record of the blocks that embed it, returning its
    /// `source_container_id` if it was there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn delete_synced_block(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("DELETE FROM synced_blocks WHERE id = ");
            sql.bind(Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push(" RETURNING source_container_id");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(row.id(0)?))
        })
        .await
    }
}

/// Puts down the synced blocks the body of `block` embeds now, in place of those it
/// embedded: a synced block of its own workspace, never in a diary. Only
/// [`crate::block_derived::refresh`] makes it, with the rest of what follows from a block.
pub(crate) async fn refresh_usages(
    scope: &mut Scope<'_>,
    block: &Block,
    _: Refreshing,
) -> Result<(), StoreError> {
    let embedded: BTreeSet<&str> = block
        .body
        .as_ref()
        .map_or_default(|body| body.synced_block_ids().into_iter().collect());
    let mut gone = scope.sql("DELETE FROM synced_block_usages WHERE block_id = ");
    gone.bind(Id(&block.id));
    if !embedded.is_empty() {
        gone.push(" AND synced_block_id NOT IN (")
            .bind_list(embedded.iter().map(|id| Id(id)))
            .push(")");
    }
    scope.execute(gone).await?;
    if embedded.is_empty() {
        return Ok(());
    }
    let now = scope.now_millis();
    let mut new = scope.sql(
        "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
         SELECT sb.org_id, sb.id, b.id, ",
    );
    new.bind(Time(now))
        .push(
            " FROM blocks AS b \
             JOIN containers AS c ON c.id = b.container_id AND c.org_id = b.org_id \
             JOIN synced_blocks AS sb ON sb.org_id = b.org_id AND sb.workspace_id = c.workspace_id \
             WHERE c.kind <> 'diary' AND b.id = ",
        )
        .bind(Id(&block.id))
        .push(" AND sb.id IN (")
        .bind_list(embedded.iter().map(|id| Id(id)))
        .push(") ON CONFLICT DO NOTHING");
    scope.execute(new).await?;
    Ok(())
}

/// Forgets which synced blocks `block_id` embedded: a block removed for good.
pub(crate) async fn forget_usages_of(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM synced_block_usages WHERE block_id = ");
    sql.bind(Id(block_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets which synced blocks the blocks that are gone for good embedded: those neither
/// among the blocks nor in the trash of the row's organization.
pub(crate) async fn forget_gone_blocks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut statement = SqlFragment::of(&[
        "DELETE FROM synced_block_usages WHERE NOT EXISTS (SELECT 1 FROM blocks b \
         WHERE b.id = synced_block_usages.block_id",
    ]);
    statement
        .push_fragment(&scope.same_organization(&[("b", "synced_block_usages")]))
        .push(
            ") AND NOT EXISTS (SELECT 1 FROM deleted_blocks d \
             WHERE d.id = synced_block_usages.block_id",
        )
        .push_fragment(&scope.same_organization(&[("d", "synced_block_usages")]))
        .push(")");
    scope.execute(scope.sql(&statement)).await?;
    Ok(())
}

async fn count_in_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<usize, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*) FROM synced_blocks WHERE workspace_id = ");
    sql.bind(Id(workspace_id));
    let count = scope.first::<i64>(sql).await?.unwrap_or(0);
    Ok(usize::try_from(count).unwrap_or(usize::MAX))
}

/// Removes the synced blocks of `workspace_id` that no body embeds, nor one in the trash,
/// and that nobody wrote since `written_before`.
async fn remove_unused(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    written_before: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM synced_blocks AS sb WHERE sb.workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND sb.updated_at < ", Time(written_before))
        .push(
            " AND NOT EXISTS (SELECT 1 FROM synced_block_usages AS u \
             WHERE u.org_id = sb.org_id AND u.synced_block_id = sb.id)",
        );
    let removed = scope.execute(sql).await?;
    tracing::debug!(
        workspace_id,
        removed,
        "unused synced blocks removed at the cap"
    );
    Ok(())
}

async fn is_syncable_container(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    container_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM containers WHERE id = ");
    sql.bind(Id(container_id))
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push(" AND kind <> 'diary'");
    scope.exists(sql).await
}
