//! Watermark summary of a user's own trashed records in one workspace, used to detect
//! mid-export restore or purge transitions between the live walk and the trash walk.

use super::own::WRITTEN_TYPES;
use super::require_id;
use super::trash::{TRASHED_OF_WORKSPACE, push_holds_own_trash};
use crate::Store;
use crate::db::{Id, Sql, TimeMicros};
use crate::error::StoreError;

/// Compact fingerprint of a user's trashed containers and blocks in one workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnTrashWatermark {
    /// Count of matching rows in `deleted_containers`.
    pub container_count: i64,
    /// Order-independent XOR digest of matching `deleted_containers.id` values.
    pub container_xor: i64,
    /// Latest `deleted_at` (Unix epoch microseconds) among matching `deleted_containers`.
    pub container_max_deleted: Option<i64>,
    /// Count of matching rows in `deleted_blocks`.
    pub block_count: i64,
    /// Order-independent XOR digest of matching `deleted_blocks.id` values.
    pub block_xor: i64,
    /// Latest `deleted_at` (Unix epoch microseconds) among matching `deleted_blocks`.
    pub block_max_deleted: Option<i64>,
}

impl OwnTrashWatermark {
    /// Whether the workspace held any matching trashed containers or blocks.
    #[must_use]
    pub const fn has_trash(&self) -> bool {
        self.container_count > 0 || self.block_count > 0
    }

    /// Whether any pre-existing trashed container or block present in `self` changed
    /// (restored, purged, or swapped) when re-checked as `after` under
    /// [`WatermarkScope::UpTo`].
    #[must_use]
    pub const fn changed_in(&self, after: &Self) -> bool {
        self.container_count != after.container_count
            || self.container_xor != after.container_xor
            || self.block_count != after.block_count
            || self.block_xor != after.block_xor
    }
}

/// Which rows [`Store::own_trash_watermark`] aggregates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatermarkScope {
    /// All rows currently in the trash for the user and workspace (taken before live walk).
    Current,
    /// Only rows with `deleted_at` at or before the pre-walk maxima of `before` (taken
    /// after the trash walk to ignore records newly trashed during the run).
    UpTo(OwnTrashWatermark),
}

/// Pushes the `tc` CTE matching the user's own trashed containers in `workspace_id`.
fn push_containers_cte(
    sql: &mut Sql,
    (user_id, workspace_id): (&str, &str),
    scope: WatermarkScope,
) {
    if let WatermarkScope::UpTo(before) = scope
        && before.container_max_deleted.is_none()
    {
        sql.push("SELECT NULL::uuid AS id, NULL::timestamptz AS deleted_at WHERE false");
        return;
    }
    sql.push("SELECT d.id, d.deleted_at FROM deleted_containers AS d WHERE d.workspace_id = ")
        .bind(Id(workspace_id));
    if let WatermarkScope::UpTo(before) = scope
        && let Some(max_deleted) = before.container_max_deleted
    {
        sql.push_bind(" AND d.deleted_at <= ", TimeMicros(max_deleted));
    }
    sql.push_bind(TRASHED_OF_WORKSPACE, Id(user_id))
        .push_bind(")) AND (d.container ->> 'createdBy' = ", user_id)
        .push(" OR");
    push_holds_own_trash(sql, ("d.id", "d.org_id"), user_id);
    sql.push(")");
}

/// Pushes the `tb` CTE matching trashed blocks in `workspace_id` that the user wrote or
/// commented on inline.
fn push_blocks_cte(sql: &mut Sql, (user_id, workspace_id): (&str, &str), scope: WatermarkScope) {
    if let WatermarkScope::UpTo(before) = scope
        && before.block_max_deleted.is_none()
    {
        sql.push("SELECT NULL::uuid AS id, NULL::timestamptz AS deleted_at WHERE false");
        return;
    }
    sql.push("SELECT t.id, t.deleted_at FROM deleted_blocks AS t WHERE t.block_type IN (")
        .bind_list(WRITTEN_TYPES.iter().map(|kind| kind.as_str()))
        .push(") AND (t.block -> 'fields' -> 'isTemplate')::text IS DISTINCT FROM 'true'")
        .push_bind(" AND (t.block ->> 'createdBy' = ", user_id)
        .push_bind(
            " OR EXISTS (SELECT 1 FROM inline_comment_messages AS m \
             JOIN inline_comment_threads AS th ON th.org_id = m.org_id AND th.id = m.thread_id \
             WHERE m.author_id = ",
            Id(user_id),
        )
        .push(" AND th.org_id = t.org_id AND th.block_id = t.id))");
    if let WatermarkScope::UpTo(before) = scope
        && let Some(max_deleted) = before.block_max_deleted
    {
        sql.push_bind(" AND t.deleted_at <= ", TimeMicros(max_deleted));
    }
    sql.push_bind(
        " AND (EXISTS (SELECT 1 FROM containers AS c \
         WHERE c.org_id = t.org_id AND c.id = t.container_id AND c.workspace_id = ",
        Id(workspace_id),
    )
    .push_bind(
        ") OR EXISTS (SELECT 1 FROM deleted_containers AS d \
         WHERE d.org_id = t.org_id AND d.id = t.container_id AND d.workspace_id = ",
        Id(workspace_id),
    )
    .push("))");
}

impl Store {
    /// Reads a compact fingerprint of `user_id`'s own trashed containers and blocks in
    /// `workspace_id`, scoped as `watermark_scope` requests.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn own_trash_watermark(
        &self,
        target: (&str, &str),
        watermark_scope: WatermarkScope,
    ) -> Result<OwnTrashWatermark, StoreError> {
        require_id(target.0)?;
        require_id(target.1)?;
        self.with_conn(async |scope| {
            // Wrapped in a top-level `SELECT` so `Scope::fetch_optional` classifies this
            // read-only CTE query on the plain-select read path.
            let mut sql = scope.sql("SELECT * FROM (WITH tc AS (");
            push_containers_cte(&mut sql, target, watermark_scope);
            sql.push("), tb AS (");
            push_blocks_cte(&mut sql, target, watermark_scope);
            sql.push(
                ") SELECT \
                 (SELECT count(*)::bigint FROM tc) AS container_count, \
                 (SELECT COALESCE(bit_xor(hashtextextended(id::text, 0)), 0)::bigint FROM tc) AS container_xor, \
                 (SELECT max(deleted_at) FROM tc) AS container_max_deleted, \
                 (SELECT count(*)::bigint FROM tb) AS block_count, \
                 (SELECT COALESCE(bit_xor(hashtextextended(id::text, 0)), 0)::bigint FROM tb) AS block_xor, \
                 (SELECT max(deleted_at) FROM tb) AS block_max_deleted) AS q",
            );
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(OwnTrashWatermark::default());
            };
            Ok(OwnTrashWatermark {
                container_count: row.int(0)?,
                container_xor: row.int(1)?,
                container_max_deleted: row.opt_time_micros(2)?,
                block_count: row.int(3)?,
                block_xor: row.int(4)?,
                block_max_deleted: row.opt_time_micros(5)?,
            })
        })
        .await
    }
}
