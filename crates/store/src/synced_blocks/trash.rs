//! The synced blocks of a container in the trash: before the container's row goes, they
//! go into its row of `deleted_containers` (`synced_blocks`) with the blocks that
//! embedded them, and come back with the container.

use std::collections::HashMap;

use fvoci_model::Container;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::{Id, LockRank, OptId, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// How many embedding blocks one statement brings back.
const BATCH: usize = 300;

/// A synced block as the trash keeps it: its own type, so that what is stored does not
/// change with the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeptSyncedBlock {
    id: String,
    title: String,
    #[serde(default)]
    body: Value,
    version: i64,
    #[serde(default)]
    created_by: String,
    created_at: i64,
    updated_at: i64,
    #[serde(default)]
    embedded_in: Vec<KeptUsage>,
}

/// A block that embedded a kept synced block, and since when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeptUsage {
    block_id: String,
    embedded_at: i64,
}

/// The synced blocks a container in the trash keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct KeptSyncedBlocks(Vec<KeptSyncedBlock>);

impl KeptSyncedBlocks {
    /// What the column holds: `None` for a container that owned no synced block.
    pub(crate) fn stored(&self) -> Option<&Self> {
        (!self.0.is_empty()).then_some(self)
    }

    /// Reads what the column holds, as [`Self::from_stored`] does, and takes the turns
    /// of these synced blocks `Alone` ([`take_turns`]): a restore does before it writes
    /// anything, so that a body written meanwhile that embeds one is committed before the
    /// restore reads the bodies, or reads the synced block back after.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::from_stored`], and [`StoreError::Database`] if a
    /// statement fails.
    pub(crate) async fn taken(scope: &mut Scope<'_>, value: Value) -> Result<Self, StoreError> {
        let kept = Self::from_stored(value)?;
        let ids: Vec<&str> = kept.0.iter().map(|synced| synced.id.as_str()).collect();
        take_turns(scope, &ids, Turn::Alone).await?;
        Ok(kept)
    }

    /// Reads what the column holds: `null` for none.
    fn from_stored(value: Value) -> Result<Self, StoreError> {
        if value.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(value).map_err(|error| StoreError::Corrupt {
            column: "synced_blocks",
            reason: error.to_string(),
        })
    }
}

/// The synced blocks `container_id` owns, with the blocks that embed them, to keep in
/// the trash. The container is held: nothing is added to it meanwhile.
pub(crate) async fn keep_for_trash(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<KeptSyncedBlocks, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, title, body_json, version, created_by, created_at, updated_at \
         FROM synced_blocks WHERE source_container_id = ",
    );
    sql.bind(Id(container_id)).push(" ORDER BY id");
    let mut kept = Vec::new();
    for row in scope.fetch_all(sql).await? {
        kept.push(KeptSyncedBlock {
            id: row.id(0)?,
            title: row.text(1)?,
            body: row.json(2, "synced_blocks.body_json")?,
            version: row.int(3)?,
            created_by: row.opt_id(4)?.unwrap_or_default(),
            created_at: row.time(5)?,
            updated_at: row.time(6)?,
            embedded_in: Vec::new(),
        });
    }
    if kept.is_empty() {
        return Ok(KeptSyncedBlocks::default());
    }
    let mut sql = scope.sql(
        "SELECT u.synced_block_id, u.block_id, u.embedded_at FROM synced_block_usages AS u \
         JOIN synced_blocks AS sb ON sb.org_id = u.org_id AND sb.id = u.synced_block_id \
         WHERE sb.source_container_id = ",
    );
    sql.bind(Id(container_id))
        .push(" ORDER BY u.synced_block_id, u.block_id");
    let mut usages: HashMap<String, Vec<KeptUsage>> = HashMap::new();
    for row in scope.fetch_all(sql).await? {
        usages.entry(row.id(0)?).or_default().push(KeptUsage {
            block_id: row.id(1)?,
            embedded_at: row.time(2)?,
        });
    }
    for synced in &mut kept {
        synced.embedded_in = usages.remove(&synced.id).unwrap_or_default();
    }
    Ok(KeptSyncedBlocks(kept))
}

/// How a transaction takes the turns of synced blocks ([`take_turns`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    /// A write of a body that embeds them: it waits only for a restore of them.
    Shared,
    /// A restore that brings them back: it waits for the writes under way.
    Alone,
}

/// Takes the turns of the synced blocks of `ids` until the transaction ends, one by one
/// in the order of their identifiers: an advisory lock keyed by each. A restore of a
/// container takes those of its synced blocks `Alone` before it writes anything, and a
/// write of a body that embeds some takes theirs `Shared` before it puts down that it
/// embeds them. So of the two, the one that comes second reads what the first
/// committed: the body that came to embed a synced block, or the synced block that came
/// back, and the usage is put down either way. Writes never wait for each other, and a
/// restore holds nothing an edit waits for when it takes them (the row of its trash).
///
/// # Errors
///
/// Returns [`StoreError::Database`] if a statement fails, past the transaction's
/// `lock_timeout` among them.
pub(crate) async fn take_turns(
    scope: &mut Scope<'_>,
    ids: &[&str],
    turn: Turn,
) -> Result<(), StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let (function, lock) = match turn {
        Turn::Shared => ("pg_advisory_xact_lock_shared", RowLock::Share),
        Turn::Alone => ("pg_advisory_xact_lock", RowLock::Update),
    };
    for id in ids {
        scope.record_lock(LockRank::SyncedBlock, id, lock);
        let mut sql = scope.sql(["SELECT ", function, "(hashtext('synced_blocks'), hashtext("]);
        sql.bind(id).push("))");
        scope.fetch_optional(sql).await?;
    }
    Ok(())
}

/// Brings back the synced blocks `container`, just restored with its blocks, kept in
/// the trash since `trashed_at`, each as it went, by whoever made it if that account is
/// still there. A block that embedded one embeds it again if it is among the blocks, of
/// the container's workspace, and its body still embeds it; a block in the trash comes
/// back to it later, through its own body. So does a block of the workspace whose body
/// came to embed one while it was away, which no row could say then. They come back past
/// the cap of the workspace, and past the share of whoever made them.
pub(crate) async fn bring_back(
    scope: &mut Scope<'_>,
    container: &Container,
    kept: KeptSyncedBlocks,
    trashed_at: Option<i64>,
) -> Result<(), StoreError> {
    if kept.0.is_empty() {
        return Ok(());
    }
    for synced in kept.0 {
        let mut sql = scope.sql(
            "INSERT INTO synced_blocks (id, workspace_id, source_container_id, title, \
             body_json, version, created_by, created_at, updated_at) VALUES (",
        );
        let body = (!synced.body.is_null()).then_some(&synced.body);
        sql.bind(Id(&synced.id))
            .push_bind(", ", Id(&container.workspace_id))
            .push_bind(", ", Id(&container.id))
            .push_bind(", ", synced.title.as_str())
            .push_bind(", ", Param::opt_jsonb(body)?)
            .push_bind(", ", synced.version)
            .push_bind(
                ", (SELECT u.id FROM users AS u WHERE u.id = ",
                OptId(&synced.created_by),
            )
            .push_bind("), ", Time(synced.created_at))
            .push_bind(", ", Time(synced.updated_at))
            .push(") ON CONFLICT DO NOTHING");
        scope.execute(sql).await?;
        for batch in synced.embedded_in.chunks(BATCH) {
            embed_again(scope, &synced.id, batch).await?;
        }
    }
    embed_where_written_since(scope, &container.id, trashed_at).await
}

/// Puts down that the blocks of the workspace written since `trashed_at` embed the synced
/// blocks of `container_id` their bodies embed: only those bodies can have come to embed
/// one while it was in the trash, so only they are read, each once (the identifiers its
/// body embeds, joined to the synced blocks that came back), and only of the kinds whose
/// bodies embed synced blocks, which the index of the blocks written lately serves.
async fn embed_where_written_since(
    scope: &mut Scope<'_>,
    container_id: &str,
    trashed_at: Option<i64>,
) -> Result<(), StoreError> {
    // `DISTINCT` keeps the read of the bodies apart from the join: each is read once.
    let mut sql = scope.sql([
        "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
         SELECT sb.org_id, sb.id, embedding.block_id, embedding.updated_at FROM (\
         SELECT DISTINCT b.org_id, b.id AS block_id, b.updated_at, \
         embedded.id #>> '{}' AS synced_block_id FROM containers AS c \
         JOIN blocks AS b ON b.org_id = c.org_id AND b.container_id = c.id \
         CROSS JOIN LATERAL jsonb_path_query(b.body, \
         '$.** ? (@.type == \"syncedBlock\").attrs.id') AS embedded(id) \
         WHERE c.kind <> 'diary' AND b.type IN ",
        crate::blocks::TITLED_BLOCK_TYPES_SQL,
        " AND c.workspace_id = (SELECT w.workspace_id FROM containers AS w WHERE w.id = ",
    ]);
    sql.bind(Id(container_id)).push(")");
    if let Some(at) = trashed_at {
        sql.push_bind(" AND b.updated_at >= ", Time(at));
    }
    sql.push(
        ") AS embedding JOIN synced_blocks AS sb ON sb.org_id = embedding.org_id \
         AND sb.id::text = embedding.synced_block_id WHERE sb.source_container_id = ",
    )
    .bind(Id(container_id))
    .push(" ON CONFLICT DO NOTHING");
    scope.execute(sql).await?;
    Ok(())
}

/// Puts down again that the blocks of `batch` embed `synced_block_id`, for those that
/// are among the blocks, of its workspace and no diary, and whose bodies embed it now.
async fn embed_again(
    scope: &mut Scope<'_>,
    synced_block_id: &str,
    batch: &[KeptUsage],
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO synced_block_usages (org_id, synced_block_id, block_id, embedded_at) \
         SELECT sb.org_id, sb.id, b.id, kept.embedded_at FROM (VALUES ",
    );
    for (index, usage) in batch.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(&usage.block_id))
            .push_bind(", ", Time(usage.embedded_at))
            .push(")");
    }
    sql.push(
        ") AS kept(block_id, embedded_at) \
         JOIN blocks AS b ON b.id = kept.block_id \
         JOIN containers AS c ON c.id = b.container_id AND c.org_id = b.org_id \
         JOIN synced_blocks AS sb ON sb.org_id = b.org_id AND sb.workspace_id = c.workspace_id \
         WHERE c.kind <> 'diary' AND sb.id = ",
    )
    .bind(Id(synced_block_id))
    .push(
        " AND jsonb_path_exists(b.body, \
         '$.** ? (@.type == \"syncedBlock\" && @.attrs.id == $id)', \
         jsonb_build_object('id', sb.id::text)) \
         ON CONFLICT DO NOTHING",
    );
    scope.execute(sql).await?;
    Ok(())
}
