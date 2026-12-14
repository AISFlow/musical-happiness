//! The requesting user's own records in the trash, for their download: the containers
//! of a workspace in the trash that they made or wrote in, the live containers that
//! hold blocks or inline comments of theirs in the trash, those blocks and inline
//! comments a page at a time, and a personal-space trashed trip's own snapshot. A
//! record the trash was emptied of for good is gone, and read nowhere.

use fvoci_model::{Block, ContainerKind};

use super::made::MadeAt;
use super::own::{ExportedContainer, ExportedInlineComment, WRITTEN_TYPES};
use super::{OwnBlocks, require_id};
use crate::Store;
use crate::container_kinds;
use crate::db::{Id, Scope, Sql, TimeMicros};
use crate::error::StoreError;
use crate::trash::block_from_json;
use crate::trips::TripRawData;

/// A container in the trash, as much of it as the download needs: its frame is the
/// member's only where they made it and changed it last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedTrashedContainer {
    /// The container's identifier.
    pub id: String,
    /// Its kind.
    pub kind: ContainerKind,
    /// Its title as it went to the trash.
    pub title: String,
    /// Who made it, if anybody is named.
    pub created_by: Option<String>,
    /// Who changed it last, if anybody is named.
    pub modified_by: Option<String>,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it went to the trash, in milliseconds since the Unix epoch.
    pub deleted_at: i64,
}

/// Exact `(deleted_at, id)` cursor in the `deleted_blocks` index order
/// `(deleted_at DESC, id ASC)` for [`Store::own_trashed_blocks_page`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedAt {
    /// Exact `timestamptz` instant (microseconds since the Unix epoch).
    pub(crate) instant: i64,
    /// Block identifier breaking ties within the same microsecond.
    pub(crate) id: String,
}

/// A block in the trash, as it was when it went there.
#[derive(Debug, Clone, PartialEq)]
pub struct TrashedBlock {
    /// The block, its body as it was stored.
    pub block: Block,
    /// When it went to the trash, in milliseconds since the Unix epoch.
    pub deleted_at: i64,
    /// Exact `timestamptz` instant (microseconds since the Unix epoch) for keyset
    /// pagination and watermark comparisons.
    deleted_exact: i64,
}

impl TrashedBlock {
    /// Exact cursor for resuming [`Store::own_trashed_blocks_page`] after this block.
    #[must_use]
    pub fn cursor(&self) -> TrashedAt {
        TrashedAt {
            instant: self.deleted_exact,
            id: self.block.id.clone(),
        }
    }

    /// Raw microsecond `deleted_at` instant for watermark comparison.
    #[must_use]
    pub const fn deleted_exact(&self) -> i64 {
        self.deleted_exact
    }
}

/// A page of a container's blocks in the trash of one type by one writer
/// ([`Store::own_trashed_blocks_page`]).
#[derive(Debug, Default)]
pub struct TrashedBlockPage {
    /// The blocks, ordered by `(deleted_at DESC, id ASC)`.
    pub blocks: Vec<TrashedBlock>,
    /// Whether there may be blocks after the last of them.
    pub more: bool,
    /// Whether the page stopped short of the blocks it looked at for what their JSON weighs.
    pub cut: bool,
}

/// Outcome of reading a trashed personal trip's stored snapshot.
#[derive(Debug, Clone, PartialEq)]
pub enum TrashedTripSnapshot {
    /// The trashed trip row exists and holds a serialized trip snapshot.
    Present(Box<TripRawData>),
    /// The trashed trip row exists without a snapshot (`NULL`).
    Empty,
    /// The trashed trip row is no longer present in `deleted_containers` (restored or purged).
    Missing,
}

/// What keeps the trash's containers (`d`) of a workspace to the download's: no
/// template, and a diary only in the personal space of the user bound after it (the
/// statement closes two brackets after the bound user).
pub(super) const TRASHED_OF_WORKSPACE: &str = " AND (d.container -> 'isTemplate')::text IS DISTINCT FROM 'true' \
     AND (COALESCE(d.container ->> 'kind', 'board') <> 'diary' OR EXISTS \
     (SELECT 1 FROM organizations AS o \
      WHERE o.id = d.org_id AND o.kind = 'personal' AND o.owner_id = ";

/// Pushes a predicate matching containers `(id_col, org_col)` that hold either a block
/// in the trash of a written type that `user_id` wrote, or an inline comment message
/// `user_id` wrote on a block in the trash.
pub(super) fn push_holds_own_trash(
    sql: &mut Sql,
    (id_col, org_col): (&'static str, &'static str),
    user_id: &str,
) {
    sql.push([
        " (EXISTS (SELECT 1 FROM deleted_blocks AS t WHERE t.org_id = ",
        org_col,
        " AND t.container_id = ",
        id_col,
        " AND t.block_type IN (",
    ])
    .bind_list(WRITTEN_TYPES.iter().map(|kind| kind.as_str()))
    .push_bind(") AND t.block ->> 'createdBy' = ", user_id)
    .push([") OR EXISTS (SELECT 1 FROM inline_comment_messages AS m \
         JOIN inline_comment_threads AS th ON th.org_id = m.org_id AND th.id = m.thread_id \
         JOIN deleted_blocks AS db ON db.org_id = th.org_id AND db.id = th.block_id \
         WHERE m.author_id = "])
    .bind(Id(user_id))
    .push([
        " AND th.org_id = ",
        org_col,
        " AND th.container_id = ",
        id_col,
        "))",
    ]);
}

impl Store {
    /// One page of at most `limit` (1 to 500) of the containers of the workspace
    /// `workspace_id` in the trash that hold the user `user_id`'s own records: those
    /// they made, and those that hold a block of a type the download writes or an inline
    /// comment message on a trashed block that they wrote. A diary only in the personal
    /// space they own, and no template. By identifier, after `after_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn own_trashed_containers_page(
        &self,
        (user_id, workspace_id): (&str, &str),
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedTrashedContainer>, StoreError> {
        require_id(user_id)?;
        require_id(workspace_id)?;
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT d.id, COALESCE(d.container ->> 'kind', 'board'), \
                 COALESCE(d.container ->> 'title', ''), \
                 NULLIF(d.container ->> 'createdBy', ''), NULLIF(d.container ->> 'modifiedBy', ''), \
                 COALESCE((d.container ->> 'createdAt')::bigint, 0), d.deleted_at \
                 FROM deleted_containers AS d WHERE d.workspace_id = ",
            );
            sql.bind(Id(workspace_id))
                .push_bind(TRASHED_OF_WORKSPACE, Id(user_id))
                .push_bind(")) AND (d.container ->> 'createdBy' = ", user_id)
                .push(" OR");
            push_holds_own_trash(&mut sql, ("d.id", "d.org_id"), user_id);
            sql.push(")");
            push_page(&mut sql, "d.id", after_id, limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    Ok(ExportedTrashedContainer {
                        id: row.id(0)?,
                        kind: container_kinds::kind_from_text(&row.text(1)?)?,
                        title: row.text(2)?,
                        created_by: row.opt_text(3)?,
                        modified_by: row.opt_text(4)?,
                        created_at: row.int(5)?,
                        deleted_at: row.time(6)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// One page of at most `limit` (1 to 500) of the live containers of the workspace
    /// `workspace_id` that hold a block in the trash of a type the download writes or an
    /// inline comment message on a trashed block that the user `user_id` wrote. A diary
    /// only in the personal space they own, and no template. By identifier, after
    /// `after_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn live_containers_with_own_trash_page(
        &self,
        (user_id, workspace_id): (&str, &str),
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedContainer>, StoreError> {
        require_id(user_id)?;
        require_id(workspace_id)?;
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT b.id, b.kind, b.title, b.created_by, b.created_at \
                 FROM containers AS b WHERE b.workspace_id = ",
            );
            sql.bind(Id(workspace_id))
                .push_bind(" AND b.is_template = ", false)
                .push_bind(
                    " AND (b.kind <> 'diary' OR EXISTS (SELECT 1 FROM organizations AS o \
                     WHERE o.id = b.org_id AND o.kind = 'personal' AND o.owner_id = ",
                    Id(user_id),
                )
                .push(")) AND");
            push_holds_own_trash(&mut sql, ("b.id", "b.org_id"), user_id);
            push_page(&mut sql, "b.id", after_id, limit)?;
            let rows = scope.fetch_all(sql).await?;
            rows.iter()
                .map(|row| {
                    let id = row.id(0)?;
                    Ok(ExportedContainer {
                        kind: container_kinds::kind_from_text(&row.text(1)?)?,
                        title: row.text(2)?,
                        created_by: row.opt_id(3)?,
                        made: MadeAt {
                            instant: row.time_micros(4)?,
                            id: id.clone(),
                        },
                        id,
                    })
                })
                .collect()
        })
        .await
    }

    /// Whether the container `container_id` of the workspace `workspace_id` is in the
    /// trash: neither brought back nor removed from it for good.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn container_is_in_trash(
        &self,
        container_id: &str,
        workspace_id: &str,
    ) -> Result<bool, StoreError> {
        require_id(container_id)?;
        require_id(workspace_id)?;
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM deleted_containers WHERE id = ");
            sql.bind(Id(container_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Reads the stored trip snapshot (`settings`, `travelers`, `expenses`) of a trashed
    /// trip `container_id` in the user `user_id`'s own personal space. Shared workspaces
    /// are refused at the SQL level so travelers or expenses another member added never
    /// cross into a trashed trip's export.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`], [`StoreError::InvalidId`] or
    /// [`StoreError::Corrupt`] on failure.
    pub async fn personal_trashed_trip_snapshot(
        &self,
        (user_id, workspace_id, container_id): (&str, &str, &str),
    ) -> Result<TrashedTripSnapshot, StoreError> {
        require_id(user_id)?;
        require_id(workspace_id)?;
        require_id(container_id)?;
        self.with_conn(async |scope| {
            let mut sql =
                scope.sql("SELECT d.trip_snapshot FROM deleted_containers AS d WHERE d.id = ");
            sql.bind(Id(container_id))
                .push_bind(" AND d.workspace_id = ", Id(workspace_id))
                .push(" AND d.container ->> 'kind' = 'trip'")
                .push_bind(" AND d.container ->> 'createdBy' = ", user_id)
                .push_bind(
                    " AND EXISTS (SELECT 1 FROM organizations AS o \
                     WHERE o.id = d.org_id AND o.kind = 'personal' AND o.owner_id = ",
                    Id(user_id),
                )
                .push(")");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(TrashedTripSnapshot::Missing);
            };
            let val = row.json(0, "trip_snapshot")?;
            if val.is_null() {
                return Ok(TrashedTripSnapshot::Empty);
            }
            serde_json::from_value(val)
                .map(|raw| TrashedTripSnapshot::Present(Box::new(raw)))
                .map_err(|error| StoreError::Corrupt {
                    column: "trip_snapshot",
                    reason: error.to_string(),
                })
        })
        .await
    }

    /// Reads one page of the blocks in the trash `blocks` names (of one type, of one
    /// container, by one writer), in index order `(deleted_at DESC, id ASC)` after
    /// `after`: at most `limit` (`1..=500`), and past the first only as many as keep
    /// their stored JSON within `budget` bytes together, as
    /// [`Store::blocks_for_container_page`] weighs them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`], [`StoreError::InvalidId`] or
    /// [`StoreError::Corrupt`] on failure.
    pub async fn own_trashed_blocks_page(
        &self,
        blocks: OwnBlocks<'_>,
        after: Option<&TrashedAt>,
        limit: i64,
        budget: i64,
    ) -> Result<TrashedBlockPage, StoreError> {
        require_id(blocks.container_id)?;
        require_id(blocks.written_by)?;
        if let Some(cursor) = after {
            require_id(&cursor.id)?;
        }
        let limit = limit.clamp(1, 500);
        self.with_conn(async |scope| {
            let sql = trashed_page_sql(scope, blocks, after, limit, budget);
            let rows = scope.fetch_all(sql).await?;
            let seen = rows.first().map(|row| row.int(2)).transpose()?;
            let mut page = TrashedBlockPage::default();
            for row in &rows {
                page.blocks.push(TrashedBlock {
                    block: block_from_json(row, 0)?,
                    deleted_at: row.time(1)?,
                    deleted_exact: row.time_micros(1)?,
                });
            }
            page.cut = seen.is_some_and(|seen| {
                usize::try_from(seen).is_ok_and(|seen| page.blocks.len() < seen)
            });
            page.more = page.cut || seen == Some(limit);
            Ok(page)
        })
        .await
    }

    /// Reads one keyset-paginated page of the inline comment messages `user_id` wrote on
    /// blocks in the trash of `container_id`, after `after_id`, by identifier, each
    /// marked `in_trash: true` and without the thread's quoted anchor text.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_trashed_inline_comments_page(
        &self,
        user_id: &str,
        container_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedInlineComment>, StoreError> {
        require_id(user_id)?;
        require_id(container_id)?;
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT m.id, t.id, t.block_id, m.body, m.created_at, m.edited_at \
                 FROM inline_comment_messages AS m \
                 JOIN inline_comment_threads AS t ON t.org_id = m.org_id AND t.id = m.thread_id \
                 WHERE EXISTS (SELECT 1 FROM deleted_blocks AS d \
                               WHERE d.org_id = t.org_id AND d.id = t.block_id) \
                 AND m.author_id = ",
            );
            sql.bind(Id(user_id))
                .push_bind(" AND t.container_id = ", Id(container_id));
            push_page(&mut sql, "m.id", after_id, limit)?;
            let rows = scope.fetch_all(sql).await?;
            let mut out = Vec::with_capacity(rows.len());
            for row in &rows {
                out.push(ExportedInlineComment {
                    id: row.id(0)?,
                    thread_id: row.id(1)?,
                    block_id: row.id(2)?,
                    body: row.text(3)?,
                    created_at: row.time(4)?,
                    edited_at: row.opt_time(5)?,
                    in_trash: true,
                });
            }
            Ok(out)
        })
        .await
    }
}

/// Pushes the rows past `after_id` by the identifier `key`, and at most `limit` of them
/// (1 to 500), in that order.
fn push_page(
    sql: &mut Sql,
    key: &'static str,
    after_id: Option<&str>,
    limit: i64,
) -> Result<(), StoreError> {
    if let Some(after) = after_id {
        require_id(after)?;
        sql.push_bind([" AND ", key, " > "], Id(after));
    }
    sql.push_bind([" ORDER BY ", key, " LIMIT "], limit.clamp(1, 500));
    Ok(())
}

/// Pushes one index-ordered scan branch of [`trashed_page_sql`] against
/// `deleted_blocks_container_type_deleted_at_idx (container_id, block_type, deleted_at DESC, id)`.
/// Keeping `ORDER BY deleted_at DESC, id ASC LIMIT $limit` inside each branch ensures
/// PostgreSQL stops each index scan after at most `limit` matching rows instead of
/// scanning and sorting the rest of the container.
fn push_trashed_branch(
    sql: &mut Sql,
    blocks: OwnBlocks<'_>,
    bound: Option<(&'static str, &TrashedAt)>,
    limit: i64,
) {
    sql.push(
        "SELECT id AS page_id, org_id AS page_org, deleted_at AS page_at, \
         octet_length(block::text)::bigint AS page_size \
         FROM deleted_blocks WHERE container_id = ",
    )
    .bind(Id(blocks.container_id))
    .push_bind(" AND block_type = ", blocks.block_type.as_str());
    match bound {
        Some(("=", after)) => {
            sql.push_bind(" AND deleted_at = ", TimeMicros(after.instant))
                .push_bind(" AND id > ", Id(&after.id));
        }
        Some(("<", after)) => {
            sql.push_bind(" AND deleted_at < ", TimeMicros(after.instant));
        }
        _ => {}
    }
    sql.push_bind(" AND block ->> 'createdBy' = ", blocks.written_by)
        .push_bind(" ORDER BY deleted_at DESC, id ASC LIMIT ", limit);
}

/// The statement of [`Store::own_trashed_blocks_page`]: `block`, `deleted_at` and how
/// many blocks the page looked at, ordered by `(deleted_at DESC, id ASC)` via
/// `deleted_blocks_container_type_deleted_at_idx` without sorting the container's rows.
/// Because the index has mixed sort directions (`deleted_at DESC, id ASC`), cursor pages
/// use two index-sought `UNION ALL` branches merged lazily via `MergeAppend`.
pub(crate) fn trashed_page_sql(
    scope: &Scope<'_>,
    blocks: OwnBlocks<'_>,
    after: Option<&TrashedAt>,
    limit: i64,
    budget: i64,
) -> Sql {
    // Wrapped in a top-level `SELECT` so `Scope::fetch_all` classifies this read-only
    // CTE query on the plain-select read path.
    let mut sql = scope.sql("SELECT block, deleted_at, page_seen FROM (WITH page AS (");
    if let Some(after) = after {
        sql.push("(");
        push_trashed_branch(&mut sql, blocks, Some(("=", after)), limit);
        sql.push(") UNION ALL (");
        push_trashed_branch(&mut sql, blocks, Some(("<", after)), limit);
        sql.push_bind(") ORDER BY page_at DESC, page_id ASC LIMIT ", limit);
    } else {
        push_trashed_branch(&mut sql, blocks, None, limit);
    }
    sql.push(
        "), weighed AS (SELECT page_id, page_org, page_at, page_size, \
         count(*) OVER () AS page_seen, \
         sum(page_size) OVER (ORDER BY page_at DESC, page_id ASC) AS page_running FROM page) \
         SELECT d.block, d.deleted_at, page_seen, weighed.page_at, weighed.page_id \
         FROM deleted_blocks AS d \
         JOIN weighed ON d.id = weighed.page_id AND d.org_id = weighed.page_org",
    )
    .push_bind(" WHERE page_running <= ", budget)
    .push(" OR page_running = page_size) AS q ORDER BY q.page_at DESC, q.page_id ASC");
    sql
}
