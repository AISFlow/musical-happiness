//! Synced blocks of a workspace (`synced_blocks`) and the blocks whose bodies embed
//! them (`synced_block_usages`).
//!
//! Which blocks embed a synced block follows from their bodies alone: it is put down
//! again with every write of a body (`refresh_usages`, from
//! `crate::block_derived::refresh`), as `body_links` is. A row stays while its block is
//! in the trash, so a synced block that only a block in the trash embeds is still in use,
//! and goes when the block is gone for good. A synced block goes into the trash with the
//! container that owns it, with the blocks that embedded it, and comes back with it
//! (`trash.rs`).

mod rows;
mod trash;

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::synced_block::{SYNCED_BLOCKS_PER_CREATOR, SYNCED_BLOCKS_PER_WORKSPACE};
use fvoci_model::{Block, BlockError, Body, BodyChange};

pub use self::rows::{
    CreateSyncedBlockOutcome, NewSyncedBlock, StoredSyncedBlock, UpdateSyncedBlockOutcome,
};
use self::rows::{SYNCED_BLOCK_COLUMNS, decode_synced_block, load_usages};
pub(crate) use self::trash::{
    KeptSyncedBlocks, Turn, bring_back, expect_turns_of_boards, expect_turns_of_containers,
    keep_for_trash, take_turn,
};
use crate::Store;
use crate::block_derived::Refreshing;
use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, SqlFragment, Time};
use crate::error::StoreError;

/// How long a synced block that no body embeds is kept from the place of a new one, in
/// milliseconds: the body that is to embed one just made is written after it.
const UNUSED_GRACE_MILLIS: i64 = 60 * 60 * 1000;

/// How many files, or synced blocks, one statement of their files names.
const FILE_BATCH: usize = 300;

impl Store {
    /// Creates a synced block in `new.workspace_id`. The workspace holds at most
    /// [`SYNCED_BLOCKS_PER_WORKSPACE`], of which one creator makes at most
    /// [`SYNCED_BLOCKS_PER_CREATOR`]: at either, those that no body embeds, live or in
    /// the trash, and that nobody wrote for an hour go first, and if none does the
    /// workspace, or the creator's share, is full. A restore of a container may bring
    /// its synced blocks back past both, as it brings back what it kept.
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
            let mut counts = count_in_workspace(scope, new.workspace_id, new.created_by).await?;
            if counts.is_full() {
                remove_unused(scope, new.workspace_id, now - UNUSED_GRACE_MILLIS).await?;
                counts = count_in_workspace(scope, new.workspace_id, new.created_by).await?;
                if counts.all >= SYNCED_BLOCKS_PER_WORKSPACE {
                    return Ok(CreateSyncedBlockOutcome::LimitReached);
                }
                if counts.made >= SYNCED_BLOCKS_PER_CREATOR {
                    return Ok(CreateSyncedBlockOutcome::ShareReached);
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
            let shown = new.body_json;
            put_down_files(scope, new.id, new.source_container_id, shown).await?;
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
                let updated = decode_synced_block(&row, usages)?;
                if !matches!(body, BodyChange::Keep) {
                    let (id, source) = (&updated.id, &updated.source_container_id);
                    put_down_files(scope, id, source, updated.body_json.as_ref()).await?;
                }
                return Ok(UpdateSyncedBlockOutcome::Updated(Box::new(updated)));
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
            forget_files(scope, &[synced_block_id.to_owned()]).await?;
            Ok(Some(row.id(0)?))
        })
        .await
    }
}

impl Store {
    /// Deletes a synced block that no body embeds, live or in the trash, as
    /// [`Store::delete_synced_block`] does; `None` if it is not there, or is embedded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn delete_unused_synced_block(
        &self,
        workspace_id: &str,
        synced_block_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("DELETE FROM synced_blocks AS sb WHERE sb.id = ");
            sql.bind(Id(synced_block_id))
                .push_bind(" AND sb.workspace_id = ", Id(workspace_id))
                .push([UNUSED, " RETURNING sb.source_container_id"]);
            let Some(source) = scope.first::<String>(sql).await? else {
                return Ok(None);
            };
            forget_files(scope, &[synced_block_id.to_owned()]).await?;
            Ok(Some(source))
        })
        .await
    }
}

/// Puts down the files the body of the synced block `id` shows, in place of those it
/// showed, as a block's are ([`crate::file_refs`]): a file only a synced block shows is
/// not collected. Each file it shows newly is asked of `container_id`, its source, and
/// held until the transaction ends, as a client's write of a block holds it.
async fn put_down_files(
    scope: &mut Scope<'_>,
    id: &str,
    container_id: &str,
    body: Option<&Body>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM file_refs WHERE block_id = ");
    sql.bind(Id(id))
        .push_bind(" AND container_id = ", Id(container_id))
        .push(" RETURNING name");
    let mut names: Vec<String> = scope.all(sql).await?;
    let shown: BTreeSet<&str> = body.map_or_default(|body| body.file_ids().into_iter().collect());
    let new: Vec<&str> = shown
        .iter()
        .copied()
        .filter(|name| !names.iter().any(|before| before == name))
        .collect();
    if !new.is_empty() {
        let mut sql = scope.sql("SELECT name FROM files WHERE container_id = ");
        sql.bind(Id(container_id))
            .push(" AND name IN (")
            .bind_list(new.iter().copied())
            .push(")")
            .push_lock(scope.row_lock(LockRank::Container, container_id, RowLock::KeyShare));
        let recorded: BTreeSet<String> = scope.all(sql).await?;
        if !new.iter().all(|name| recorded.contains(*name)) {
            return Err(StoreError::InvalidBlock {
                id: id.to_owned(),
                source: BlockError::BodyFileNotOfContainer,
            });
        }
    }
    for batch in shown.iter().copied().collect::<Vec<_>>().chunks(FILE_BATCH) {
        let mut sql =
            scope.sql("INSERT INTO file_refs (block_id, container_id, name, in_block) VALUES ");
        for (index, name) in batch.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" })
                .bind(Id(id))
                .push_bind(", ", Id(container_id))
                .push_bind(", ", *name)
                .push_bind(", ", true)
                .push(")");
        }
        scope.execute(sql).await?;
    }
    names.extend(shown.into_iter().map(str::to_owned));
    if names.is_empty() {
        return Ok(());
    }
    names.sort_unstable();
    names.dedup();
    crate::file_refs::mark(scope, Some((container_id, &names))).await
}

/// Forgets the files the synced blocks of `ids`, removed for good, showed: one that
/// nothing else shows is marked, to be collected after the grace period.
async fn forget_files(scope: &mut Scope<'_>, ids: &[String]) -> Result<(), StoreError> {
    let mut by_container: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for batch in ids.chunks(FILE_BATCH) {
        let mut sql = scope.sql("DELETE FROM file_refs WHERE block_id IN (");
        sql.bind_list(batch.iter().map(|id| Id(id)))
            .push(") RETURNING container_id, name");
        for row in scope.fetch_all(sql).await? {
            by_container
                .entry(row.id(0)?)
                .or_default()
                .push(row.text(1)?);
        }
    }
    for (container_id, mut names) in by_container {
        names.sort_unstable();
        names.dedup();
        crate::file_refs::mark(scope, Some((&container_id, &names))).await?;
    }
    Ok(())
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
    // Shared, after any restore of them under way: one that commits first is seen here.
    let mut sql = scope.sql("SELECT workspace_id FROM containers WHERE id = ");
    sql.bind(Id(&block.container_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    take_turn(scope, &row.id(0)?, Turn::Shared).await?;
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

/// How many synced blocks a workspace holds, and how many of them one member made.
struct Counts {
    all: usize,
    made: usize,
}

impl Counts {
    fn is_full(&self) -> bool {
        self.all >= SYNCED_BLOCKS_PER_WORKSPACE || self.made >= SYNCED_BLOCKS_PER_CREATOR
    }
}

async fn count_in_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    created_by: &str,
) -> Result<Counts, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*), COUNT(*) FILTER (WHERE created_by = ");
    sql.bind(OptId(created_by)).push_bind(
        ") FROM synced_blocks WHERE workspace_id = ",
        Id(workspace_id),
    );
    let (all, made): (i64, i64) = scope.one(sql, "a count of synced blocks").await?;
    let count = |n: i64| usize::try_from(n).unwrap_or(usize::MAX);
    Ok(Counts {
        all: count(all),
        made: count(made),
    })
}

/// Of the synced blocks `sb`, those that no body embeds, live or in the trash. A block
/// in the trash keeps its row of `synced_block_usages`, but one whose synced block was
/// away (its container in the trash) when it went has none: its body is read.
const UNUSED: &str = " AND NOT EXISTS (SELECT 1 FROM synced_block_usages AS u \
     WHERE u.org_id = sb.org_id AND u.synced_block_id = sb.id) \
     AND NOT EXISTS (SELECT 1 FROM deleted_blocks AS d WHERE d.org_id = sb.org_id \
     AND jsonb_path_exists(d.block, '$.body.** ? (@.type == \"syncedBlock\" && @.attrs.id == $id)', \
     jsonb_build_object('id', sb.id::text)))";

/// Removes the synced blocks of `workspace_id` that no body embeds, nor one in the trash,
/// and that nobody wrote since `written_before`, with the files they showed.
async fn remove_unused(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    written_before: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM synced_blocks AS sb WHERE sb.workspace_id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND sb.updated_at < ", Time(written_before))
        .push([UNUSED, " RETURNING sb.id"]);
    let removed: Vec<String> = scope.all(sql).await?;
    forget_files(scope, &removed).await?;
    tracing::debug!(
        workspace_id,
        removed = removed.len(),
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
