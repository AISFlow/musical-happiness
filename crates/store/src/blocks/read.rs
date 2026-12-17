//! Block reads, filtered listings, row decoding, and lightweight container-ownership lookups.

use std::collections::BTreeSet;

use fvoci_model::{Block, BlockType, BodySummary, TaskCount};

use super::{
    BLOCK_COLUMNS, BlockFilter, BodyPreview, EDITED_AT, LAST_COMMENT_AT_COLUMN,
    LISTED_BLOCK_COLUMNS, LISTED_BODY_TEXT, LISTED_FIRST_IMAGE, LISTED_HAS_BODY,
    LISTED_LAST_COMMENT_AT, LISTED_TASKS_DONE, LISTED_TASKS_TOTAL, ListedBlock, OLDEST_FIRST,
    PREVIEW_COLUMNS, Previews,
};
use crate::Store;
use crate::body_versions;
use crate::card_numbers;
use crate::comment_versions::EDITED_AT_COLUMN;
use crate::db::{FromRow, Id, Row, Scope, Sql, SqlFragment};
use crate::error::StoreError;

impl Store {
    /// Returns the blocks matching `filter`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_blocks(&self, filter: &BlockFilter) -> Result<Vec<Block>, StoreError> {
        self.with_conn(async |scope| get_blocks(scope, filter).await)
            .await
    }

    /// Returns the blocks that match `filter` as [`Store::get_blocks`] does, but without
    /// their bodies: each comes with what a list says about its body instead, read from
    /// what was worked out when the body was stored, and when its last comment was posted.
    ///
    /// # Errors
    ///
    /// Returns the database's error, or [`StoreError::Corrupt`] for a row that cannot be
    /// read.
    pub async fn get_listed_blocks(
        &self,
        filter: &BlockFilter,
        previews: Previews,
    ) -> Result<Vec<ListedBlock>, StoreError> {
        self.with_conn(async |scope| listed_blocks(scope, filter, previews).await)
            .await
    }

    /// Returns when the last comment on a block was posted (its `created_at`); zero if
    /// it has none. Deleted comments are in the trash and do not count.
    ///
    /// # Errors
    ///
    /// Returns the database's error.
    pub async fn get_last_comment_at(&self, block_id: &str) -> Result<i64, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                LAST_COMMENT_AT_COLUMN,
                " FROM blocks WHERE id = ",
            ]);
            sql.bind(Id(block_id));
            // No such block has no comments.
            let row = scope.fetch_optional(sql).await?;
            Ok(row
                .map(|row| row.opt_time(0))
                .transpose()?
                .flatten()
                .unwrap_or_default())
        })
        .await
    }

    /// Returns the blocks matching `ids`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotAllFound`] unless every identifier in `ids` resolves to
    /// a distinct live block (duplicate identifiers count as missing).
    pub async fn get_blocks_by_ids(&self, ids: &[String]) -> Result<Vec<Block>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let unique: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        if unique.len() != ids.len() {
            return Err(StoreError::NotAllFound {
                entity: "block",
                ids: ids.to_vec(),
            });
        }
        self.with_conn(async |scope| {
            let mut sql = select_blocks(scope);
            sql.push(" WHERE id IN (")
                .bind_list(unique.iter().copied().map(Id))
                .push(")")
                .push(OLDEST_FIRST);
            let blocks = fetch_blocks(scope, sql).await?;
            if blocks.len() == ids.len() {
                Ok(blocks)
            } else {
                Err(StoreError::NotAllFound {
                    entity: "block",
                    ids: ids.to_vec(),
                })
            }
        })
        .await
    }

    /// Returns the block with the given identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such block. A deleted block is
    /// not found.
    pub async fn get_block(&self, block_id: &str) -> Result<Block, StoreError> {
        self.with_conn(async |scope| get_block(scope, block_id).await)
            .await
    }

    /// Returns how many blocks of each type exist.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn get_block_counts_by_type(
        &self,
    ) -> Result<std::collections::BTreeMap<String, i64>, StoreError> {
        self.with_conn(async |scope| {
            let sql = scope.sql("SELECT type, COUNT(*) FROM blocks GROUP BY type");
            scope.all(sql).await
        })
        .await
    }

    /// Lightweight lookup of the live `container_id` owning `block_id`, without reading
    /// `body` or `fields`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `block_id` is invalid, or
    /// [`StoreError::Database`] if the query fails.
    pub async fn find_block_container_id(
        &self,
        block_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| find_container_id(scope, block_id).await)
            .await
    }

    /// Lightweight lookup of the `container_id` owning `block_id` in either `blocks` or
    /// `deleted_blocks`, without reading `body` or `fields`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if `block_id` is invalid, or
    /// [`StoreError::Database`] if the query fails.
    pub async fn find_any_block_container_id(
        &self,
        block_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            if let Some(id) = find_container_id(scope, block_id).await? {
                return Ok(Some(id));
            }
            let mut sql = scope.sql("SELECT container_id FROM deleted_blocks WHERE id = ");
            sql.bind(Id(block_id)).push(" LIMIT 1");
            scope.first(sql).await
        })
        .await
    }

    /// Returns the identifiers of all live room-bearing blocks (`card`, `page`, `entry`,
    /// `unit`) in `container_ids` using a single index scan per chunk, without reading
    /// `body`, `fields`, or comment timestamps.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if any container identifier is invalid, or
    /// [`StoreError::Database`] if the query fails.
    pub async fn room_block_ids_of_containers(
        &self,
        container_ids: &[String],
    ) -> Result<Vec<String>, StoreError> {
        const CHUNK: usize = 500;
        if container_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut found = BTreeSet::new();
            for chunk in container_ids.chunks(CHUNK) {
                let mut sql = scope.sql("SELECT id FROM blocks WHERE container_id IN (");
                sql.bind_list(chunk.iter().map(|id| Id(id))).push(") AND ");
                sql.push(&body_versions::with_room_sql("type"));
                for row in scope.fetch_all(sql).await? {
                    found.insert(row.id(0)?);
                }
            }
            Ok(found.into_iter().collect())
        })
        .await
    }
}

/// Starts `SELECT <block columns> FROM blocks`.
pub(crate) fn select_blocks(scope: &Scope<'_>) -> Sql {
    scope.sql([
        "SELECT ",
        BLOCK_COLUMNS,
        ", ",
        EDITED_AT_COLUMN,
        " FROM blocks",
    ])
}

pub(crate) async fn fetch_blocks(
    scope: &mut Scope<'_>,
    sql: Sql,
) -> Result<Vec<Block>, StoreError> {
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            let mut block = block_from_row(row)?;
            // A block that is no comment, and a comment never written again, has none:
            // the model says zero.
            block.edited_at = row.opt_time(EDITED_AT)?.unwrap_or_default();
            Ok(block)
        })
        .collect()
}

/// Reads a [`BlockType`] column written by the store, rejecting unknown values as
/// [`StoreError::Corrupt`].
pub(crate) fn block_type_column(
    row: &Row,
    index: usize,
    column: &'static str,
) -> Result<BlockType, StoreError> {
    let raw = row.text(index)?;
    raw.parse().map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("unknown block type {raw:?}"),
    })
}

/// The block of a row read with [`BLOCK_COLUMNS`] or [`LISTED_BLOCK_COLUMNS`]: without
/// [`Block::edited_at`].
pub(crate) fn block_from_row(row: &Row) -> Result<Block, StoreError> {
    Ok(Block {
        id: row.id(0)?,
        parent_id: row.id(1)?,
        created_by: row.id(2)?,
        modified_by: row.id(3)?,
        block_type: block_type_column(row, 4, "type")?,
        title: row.text(5)?,
        fields: row.json_map(6, "fields")?,
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
        // A block that exists is not deleted.
        deleted_at: None,
        container_id: row.id(9)?,
        number: card_numbers::number_from_row(row, 10)?,
        body: row.opt_body(11, "body")?,
        edited_at: 0,
    })
}

/// What a preview shows of the body of a listed row read with [`PREVIEW_COLUMNS`].
impl FromRow for BodyPreview {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(BodyPreview {
            text: row.text(LISTED_BODY_TEXT)?,
            first_image: row.opt_text(LISTED_FIRST_IMAGE)?,
        })
    }
}

/// The blocks `filter` matches, read in `scope` as [`Store::get_listed_blocks`] lists
/// them.
///
/// # Errors
///
/// Returns what [`Store::get_listed_blocks`] returns.
pub(crate) async fn listed_blocks(
    scope: &mut Scope<'_>,
    filter: &BlockFilter,
    previews: Previews,
) -> Result<Vec<ListedBlock>, StoreError> {
    let columns: &[&str] = match previews {
        Previews::Without => &[LISTED_BLOCK_COLUMNS, ", ", LAST_COMMENT_AT_COLUMN],
        Previews::With => &[
            LISTED_BLOCK_COLUMNS,
            ", ",
            LAST_COMMENT_AT_COLUMN,
            ", ",
            PREVIEW_COLUMNS,
        ],
    };
    let sql = filtered_blocks(scope, filter, columns);
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| listed_block_from_row(row, previews))
        .collect()
}

pub(crate) async fn get_blocks(
    scope: &mut Scope<'_>,
    filter: &BlockFilter,
) -> Result<Vec<Block>, StoreError> {
    let sql = filtered_blocks(scope, filter, &[BLOCK_COLUMNS, ", ", EDITED_AT_COLUMN]);
    fetch_blocks(scope, sql).await
}

/// The listed block of a row read with [`LISTED_BLOCK_COLUMNS`], then
/// [`LAST_COMMENT_AT_COLUMN`] and, with `previews`, [`PREVIEW_COLUMNS`].
pub(super) fn listed_block_from_row(
    row: &Row,
    previews: Previews,
) -> Result<ListedBlock, StoreError> {
    let tasks = TaskCount {
        total: count_column(row, LISTED_TASKS_TOTAL, "body_tasks_total")?,
        done: count_column(row, LISTED_TASKS_DONE, "body_tasks_done")?,
    };
    let summary = BodySummary {
        has_body: row.bool(LISTED_HAS_BODY)?,
        tasks,
    };
    Ok(ListedBlock {
        block: block_from_row(row)?,
        summary,
        last_comment_at: row.opt_time(LISTED_LAST_COMMENT_AT)?.unwrap_or_default(),
        preview: match previews {
            Previews::Without => None,
            Previews::With => Some(BodyPreview::from_row(row)?),
        },
    })
}

/// A count the store wrote, read back.
fn count_column(row: &Row, index: usize, column: &'static str) -> Result<u32, StoreError> {
    u32::try_from(row.int(index)?).map_err(|error| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}

/// The query for the blocks that match `filter`, reading `columns`.
fn filtered_blocks(scope: &Scope<'_>, filter: &BlockFilter, columns: &[&'static str]) -> Sql {
    let mut head = SqlFragment::of(&["SELECT "]);
    for part in columns {
        head.push(part);
    }
    head.push(" FROM blocks WHERE 1 = 1");
    let mut sql = scope.sql(&head);
    if let Some(container_id) = &filter.container_id {
        sql.push_bind(" AND container_id = ", Id(container_id));
    }
    if let Some(parent_id) = &filter.parent_id {
        sql.push_bind(" AND parent_id = ", Id(parent_id));
    }
    if let Some(block_type) = filter.block_type {
        sql.push_bind(" AND type = ", block_type.as_str());
    }
    sql.push(OLDEST_FIRST).push_page(filter.paging);
    sql
}

/// Lightweight lookup of the container ID owning `block_id` without reading `body` or
/// `fields`, used to determine which container lock to acquire before reading the block.
pub(crate) async fn find_container_id(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT container_id FROM blocks WHERE id = ");
    sql.bind(Id(block_id));
    scope.first(sql).await
}

/// Bulk lookup of distinct `container_id`s for `block_ids` without reading `body` or
/// `fields`, chunked well below bind-parameter limits.
pub(crate) async fn find_container_ids(
    scope: &mut Scope<'_>,
    block_ids: &[String],
) -> Result<Vec<String>, StoreError> {
    const CHUNK: usize = 500;
    if block_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = BTreeSet::new();
    for chunk in block_ids.chunks(CHUNK) {
        let mut sql = scope.sql("SELECT DISTINCT container_id FROM blocks WHERE id IN (");
        sql.bind_list(chunk.iter().map(|id| Id(id))).push(")");
        for row in scope.fetch_all(sql).await? {
            found.insert(row.id(0)?);
        }
    }
    Ok(found.into_iter().collect())
}

pub(crate) async fn find_block(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Option<Block>, StoreError> {
    let mut sql = select_blocks(scope);
    sql.push_bind(" WHERE id = ", Id(block_id));
    Ok(fetch_blocks(scope, sql).await?.into_iter().next())
}

pub(crate) async fn get_block(scope: &mut Scope<'_>, block_id: &str) -> Result<Block, StoreError> {
    find_block(scope, block_id)
        .await?
        .ok_or_else(|| StoreError::not_found(format_args!("block ID={block_id}")))
}
