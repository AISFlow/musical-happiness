//! Persistence for workspace-scoped bi-directional synced blocks (`synced_blocks`) and
//! their host block usage links (`synced_block_usages`).

mod rows;

use fvoci_model::Body;
use fvoci_model::synced_block::{SYNCED_BLOCK_USAGES_MAX, SYNCED_BLOCKS_PER_WORKSPACE};

pub use self::rows::{
    AttachUsageOutcome, CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock,
    StoredUsageTarget, UpdateSyncedBlockOutcome,
};
use self::rows::{decode_synced_block, load_usages};
use crate::Store;
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// Creates a new synced block inside `workspace_id`, enforcing the per-workspace limit
    /// atomically under a workspace row lock and rejecting `diary` containers.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn create_synced_block(
        &self,
        new: NewSyncedBlock<'_>,
    ) -> Result<CreateSyncedBlockOutcome, StoreError> {
        self.transaction(async |scope| {
            let ws_lock = scope.row_lock(LockRank::Workspace, new.workspace_id, RowLock::Update);
            let mut lock_ws = scope.sql("SELECT 1 FROM workspaces WHERE id = ");
            lock_ws.bind(Id(new.workspace_id)).push_lock(ws_lock);
            if scope.fetch_optional(lock_ws).await?.is_none() {
                return Ok(CreateSyncedBlockOutcome::SourceNotFound);
            }
            let mut count_sql =
                scope.sql("SELECT COUNT(*) FROM synced_blocks WHERE workspace_id = ");
            count_sql.bind(Id(new.workspace_id));
            let existing = scope.first::<i64>(count_sql).await?.unwrap_or(0);
            if usize::try_from(existing).unwrap_or(usize::MAX) >= SYNCED_BLOCKS_PER_WORKSPACE {
                return Ok(CreateSyncedBlockOutcome::LimitReached);
            }
            if !is_syncable_container(scope, new.workspace_id, new.source_container_id).await? {
                return Ok(CreateSyncedBlockOutcome::SourceNotFound);
            }
            if let Some(block_id) = new.initial_block_id
                && !is_syncable_host_block(scope, new.source_container_id, block_id).await?
            {
                return Ok(CreateSyncedBlockOutcome::BlockNotFound);
            }
            let now = scope.now_millis();
            let mut insert = scope.sql(
                "INSERT INTO synced_blocks (id, workspace_id, source_container_id, title, \
                 body_json, body_markdown, version, created_by, created_at, updated_at) VALUES (",
            );
            insert
                .bind(Id(new.id))
                .push_bind(", ", Id(new.workspace_id))
                .push_bind(", ", Id(new.source_container_id))
                .push_bind(", ", new.title)
                .push_bind(", ", Param::jsonb(new.body_json.document())?)
                .push_bind(", ", new.body_markdown)
                .push(", 1")
                .push_bind(", ", OptId(new.created_by))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(insert).await?;
            if let Some(block_id) = new.initial_block_id {
                upsert_usage(scope, new.id, new.source_container_id, block_id, now).await?;
            }
            let usages = load_usages(scope, new.id).await?;
            Ok(CreateSyncedBlockOutcome::Created(Box::new(
                StoredSyncedBlock {
                    id: new.id.to_owned(),
                    workspace_id: new.workspace_id.to_owned(),
                    source_container_id: new.source_container_id.to_owned(),
                    title: new.title.to_owned(),
                    body_json: new.body_json.clone(),
                    body_markdown: new.body_markdown.to_owned(),
                    version: 1,
                    created_by: new.created_by.to_owned(),
                    created_at: now,
                    updated_at: now,
                    usages,
                },
            )))
        })
        .await
    }

    /// Reads one synced block and all of its active usages in `workspace_id`.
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
            let mut sql = scope.sql(
                "SELECT id, workspace_id, source_container_id, title, body_json, body_markdown, \
                 version, created_by, created_at, updated_at FROM synced_blocks WHERE id = ",
            );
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

    /// Atomically updates a synced block when its stored version equals `expected_version`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn update_synced_block(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
        title: Option<&str>,
        body_json: &Body,
        body_markdown: &str,
        expected_version: i64,
    ) -> Result<UpdateSyncedBlockOutcome, StoreError> {
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let mut sql = scope.sql("UPDATE synced_blocks SET ");
            if let Some(title) = title {
                sql.push_bind("title = ", title).push(", ");
            }
            sql.push_bind("body_json = ", Param::jsonb(body_json.document())?)
                .push_bind(", body_markdown = ", body_markdown)
                .push(", version = version + 1")
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND version = ", expected_version)
                .push(
                    " RETURNING id, workspace_id, source_container_id, title, body_json, \
                     body_markdown, version, created_by, created_at, updated_at",
                );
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

    /// Records or refreshes a host block usage of a synced block inside `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn attach_synced_block_usage(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
        container_id: &str,
        block_id: &str,
    ) -> Result<AttachUsageOutcome, StoreError> {
        self.transaction(async |scope| {
            let sb_lock = scope.row_lock(LockRank::SyncedBlock, synced_block_id, RowLock::Update);
            let mut lock_sb =
                scope.sql("SELECT source_container_id, version FROM synced_blocks WHERE id = ");
            lock_sb
                .bind(Id(synced_block_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_lock(sb_lock);
            let Some(row) = scope.fetch_optional(lock_sb).await? else {
                return Ok(AttachUsageOutcome::SyncedBlockNotFound);
            };
            let source_container_id = row.id(0)?;
            let version = row.int(1)?;
            if !is_syncable_container(scope, workspace_id, container_id).await?
                || !is_syncable_host_block(scope, container_id, block_id).await?
            {
                return Ok(AttachUsageOutcome::TargetNotFound);
            }
            let mut has_existing =
                scope.sql("SELECT 1 FROM synced_block_usages WHERE synced_block_id = ");
            has_existing
                .bind(Id(synced_block_id))
                .push_bind(" AND block_id = ", Id(block_id));
            if !scope.exists(has_existing).await? {
                let mut count_sql =
                    scope.sql("SELECT COUNT(*) FROM synced_block_usages WHERE synced_block_id = ");
                count_sql.bind(Id(synced_block_id));
                let count = scope.first::<i64>(count_sql).await?.unwrap_or(0);
                if usize::try_from(count).unwrap_or(usize::MAX) >= SYNCED_BLOCK_USAGES_MAX {
                    return Ok(AttachUsageOutcome::LimitReached);
                }
            }
            let now = scope.now_millis();
            upsert_usage(scope, synced_block_id, container_id, block_id, now).await?;
            Ok(AttachUsageOutcome::Attached {
                source_container_id,
                version,
            })
        })
        .await
    }

    /// Looks up the owning container of a synced block and the container of a specific usage.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn get_synced_block_usage_target(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
        block_id: &str,
    ) -> Result<Option<StoredUsageTarget>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT sb.source_container_id, sb.version, u.container_id \
                 FROM synced_blocks AS sb \
                 LEFT JOIN synced_block_usages AS u \
                   ON u.org_id = sb.org_id AND u.synced_block_id = sb.id AND u.block_id = ",
            );
            sql.bind(Id(block_id))
                .push_bind(" WHERE sb.id = ", Id(synced_block_id))
                .push_bind(" AND sb.workspace_id = ", Id(workspace_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(StoredUsageTarget {
                source_container_id: row.id(0)?,
                version: row.int(1)?,
                usage_container_id: row.opt_id(2)?,
            }))
        })
        .await
    }

    /// Removes one host block usage row of a synced block in `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn detach_synced_block_usage(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
        block_id: &str,
    ) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql(
                "DELETE FROM synced_block_usages AS u USING synced_blocks AS sb \
                 WHERE u.org_id = sb.org_id AND u.synced_block_id = sb.id \
                   AND sb.workspace_id = ",
            );
            sql.bind(Id(workspace_id))
                .push_bind(" AND u.synced_block_id = ", Id(synced_block_id))
                .push_bind(" AND u.block_id = ", Id(block_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Deletes a synced block (and cascades its usage links), returning its
    /// `source_container_id` if deleted.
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

async fn is_syncable_host_block(
    scope: &mut Scope<'_>,
    container_id: &str,
    block_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT 1 FROM blocks WHERE id = ");
    sql.bind(Id(block_id))
        .push_bind(" AND container_id = ", Id(container_id))
        .push(" AND type IN ('card', 'page', 'unit')");
    scope.exists(sql).await
}

async fn upsert_usage(
    scope: &mut Scope<'_>,
    synced_block_id: &str,
    container_id: &str,
    block_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let conflict = scope.tenant_conflict(&["synced_block_id", "block_id"]);
    let mut sql = scope.sql(
        "INSERT INTO synced_block_usages (synced_block_id, container_id, block_id, updated_at) \
         VALUES (",
    );
    sql.bind(Id(synced_block_id))
        .push_bind(", ", Id(container_id))
        .push_bind(", ", Id(block_id))
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT ")
        .push(&conflict)
        .push(
            " DO UPDATE SET container_id = EXCLUDED.container_id, updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}
