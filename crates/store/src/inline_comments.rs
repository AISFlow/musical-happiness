//! Anchored inline comment threads (`inline_comment_threads`) and their ordered
//! messages (`inline_comment_messages`), behind `org_wall` RLS.
//!
//! All mutating operations ([`write`]) lock the owning live block row (`LockRank::Block`,
//! `RowLock::NoKeyUpdate`) before checking per-block (`<= 300`) or per-thread (`<= 100`)
//! limits, preventing TOCTOU cap bypasses and cross-operation lock inversions.

mod mentions;
mod write;

use std::collections::BTreeMap;

use fvoci_model::inline_comment::{
    INLINE_COMMENT_THREADS_PER_BLOCK_MAX, InlineCommentMessage, InlineCommentStatus,
    InlineCommentStatusFilter, InlineCommentThread,
};
use fvoci_model::is_id;

use crate::Store;
use crate::db::{Id, Row, Scope, SqlFragment};
use crate::error::StoreError;

/// Maximum number of thread IDs bound in a single `IN (...)` batch query.
const BATCH: usize = 300;

/// Columns read for one [`InlineCommentThread`] row (without its messages).
const THREAD_COLUMNS: &str = "t.id, t.workspace_id, t.container_id, t.block_id, \
     t.anchor_quote, t.status, t.created_by, t.resolved_by, t.resolved_at, t.created_at, \
     t.updated_at";

/// Columns read for one [`InlineCommentMessage`] row.
const MESSAGE_COLUMNS: &str = "m.id, m.thread_id, m.author_id, m.body, m.edited_at, m.created_at";

/// The block location targeted by an inline comment operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineCommentPlace<'a> {
    /// Workspace holding the container and block.
    pub workspace_id: &'a str,
    /// Container (wiki, board, or course) holding the block.
    pub container_id: &'a str,
    /// Block (page, card, or unit) anchored by the thread.
    pub block_id: &'a str,
}

impl Store {
    /// Lists inline comment threads on `block_id` in `workspace_id`, filtered by `filter`,
    /// ordered by `(created_at ASC, id ASC)`, with each thread's messages batch-loaded in
    /// the same order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails or [`StoreError::Corrupt`] if a
    /// stored status cannot be decoded.
    pub async fn list_inline_comment_threads(
        &self,
        workspace_id: &str,
        block_id: &str,
        filter: InlineCommentStatusFilter,
    ) -> Result<Vec<InlineCommentThread>, StoreError> {
        if !is_id(workspace_id) || !is_id(block_id) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                THREAD_COLUMNS,
                " FROM inline_comment_threads AS t WHERE t.workspace_id = ",
            ]);
            sql.bind(Id(workspace_id))
                .push_bind(" AND t.block_id = ", Id(block_id));
            match filter {
                InlineCommentStatusFilter::Open => {
                    sql.push_bind(" AND t.status = ", InlineCommentStatus::Open.as_str());
                }
                InlineCommentStatusFilter::Resolved => {
                    sql.push_bind(" AND t.status = ", InlineCommentStatus::Resolved.as_str());
                }
                InlineCommentStatusFilter::All => {}
            }
            let limit = i64::try_from(INLINE_COMMENT_THREADS_PER_BLOCK_MAX).unwrap_or(300);
            sql.push_bind(" ORDER BY t.created_at ASC, t.id ASC LIMIT ", limit);
            let rows = scope.fetch_all(sql).await?;
            let mut threads = Vec::with_capacity(rows.len());
            for row in &rows {
                threads.push(decode_thread(row)?);
            }
            attach_messages(scope, &mut threads).await?;
            Ok(threads)
        })
        .await
    }

    /// Reads one inline comment thread on `block_id` in `workspace_id` with its messages.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails or [`StoreError::Corrupt`] if a
    /// stored status cannot be decoded.
    pub async fn get_inline_comment_thread(
        &self,
        workspace_id: &str,
        block_id: &str,
        thread_id: &str,
    ) -> Result<Option<InlineCommentThread>, StoreError> {
        if !is_id(workspace_id) || !is_id(block_id) || !is_id(thread_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| fetch_thread(scope, workspace_id, block_id, thread_id).await)
            .await
    }

    /// Reads one message belonging to `thread_id` on `block_id` in `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn get_inline_comment_message(
        &self,
        workspace_id: &str,
        block_id: &str,
        thread_id: &str,
        message_id: &str,
    ) -> Result<Option<InlineCommentMessage>, StoreError> {
        if !is_id(workspace_id) || !is_id(block_id) || !is_id(thread_id) || !is_id(message_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                MESSAGE_COLUMNS,
                " FROM inline_comment_messages AS m \
                 JOIN inline_comment_threads AS t ON t.id = m.thread_id",
            ]);
            sql.push(&scope.same_organization(&[("t", "m")]))
                .push_bind(" WHERE m.id = ", Id(message_id))
                .push_bind(" AND m.thread_id = ", Id(thread_id))
                .push_bind(" AND t.block_id = ", Id(block_id))
                .push_bind(" AND t.workspace_id = ", Id(workspace_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            Ok(Some(decode_message(&row)?))
        })
        .await
    }
}

/// Clears actor references to an erased user across inline comment threads and messages
/// while preserving shared collaborative discussion content.
pub(crate) async fn forget_actor(scope: &mut Scope<'_>, user_id: &str) -> Result<(), StoreError> {
    let mut sql =
        scope.sql("UPDATE inline_comment_threads SET created_by = NULL WHERE created_by = ");
    sql.changing_no_access().bind(Id(user_id));
    scope.execute(sql).await?;

    let mut sql =
        scope.sql("UPDATE inline_comment_threads SET resolved_by = NULL WHERE resolved_by = ");
    sql.changing_no_access().bind(Id(user_id));
    scope.execute(sql).await?;

    let mut sql =
        scope.sql("UPDATE inline_comment_messages SET author_id = NULL WHERE author_id = ");
    sql.changing_no_access().bind(Id(user_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets the threads, and with them their messages, of blocks gone for good: neither
/// among the blocks nor in the trash of the thread's organization. A block in the trash
/// keeps its threads, to bring them back with it.
pub(crate) async fn forget_gone_blocks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut statement =
        SqlFragment::of(
            &["DELETE FROM inline_comment_threads AS t WHERE NOT EXISTS \
         (SELECT 1 FROM blocks AS b WHERE b.id = t.block_id"],
        );
    statement
        .push_fragment(&scope.same_organization(&[("b", "t")]))
        .push(") AND NOT EXISTS (SELECT 1 FROM deleted_blocks AS d WHERE d.id = t.block_id")
        .push_fragment(&scope.same_organization(&[("d", "t")]))
        .push(")");
    let mut sql = scope.sql(&statement);
    sql.changing_no_access();
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets the threads, and with them their messages, of the block `block_id`, removed
/// for good without going through the trash.
pub(crate) async fn forget_block(scope: &mut Scope<'_>, block_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("DELETE FROM inline_comment_threads WHERE block_id = ");
    sql.changing_no_access().bind(Id(block_id));
    scope.execute(sql).await?;
    Ok(())
}

async fn fetch_thread(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    block_id: &str,
    thread_id: &str,
) -> Result<Option<InlineCommentThread>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        THREAD_COLUMNS,
        " FROM inline_comment_threads AS t WHERE t.id = ",
    ]);
    sql.bind(Id(thread_id))
        .push_bind(" AND t.block_id = ", Id(block_id))
        .push_bind(" AND t.workspace_id = ", Id(workspace_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let mut threads = vec![decode_thread(&row)?];
    attach_messages(scope, &mut threads).await?;
    Ok(threads.pop())
}

async fn attach_messages(
    scope: &mut Scope<'_>,
    threads: &mut [InlineCommentThread],
) -> Result<(), StoreError> {
    if threads.is_empty() {
        return Ok(());
    }
    let mut by_thread: BTreeMap<String, Vec<InlineCommentMessage>> = BTreeMap::new();
    let ids: Vec<&str> = threads.iter().map(|t| t.id.as_str()).collect();
    for batch in ids.chunks(BATCH) {
        let mut sql = scope.sql([
            "SELECT ",
            MESSAGE_COLUMNS,
            " FROM inline_comment_messages AS m WHERE m.thread_id IN (",
        ]);
        sql.bind_list(batch.iter().map(|id| Id(id)))
            .push(") ORDER BY m.created_at ASC, m.id ASC");
        for row in &scope.fetch_all(sql).await? {
            let msg = decode_message(row)?;
            by_thread
                .entry(msg.thread_id.clone())
                .or_default()
                .push(msg);
        }
    }
    for thread in threads {
        thread.messages = by_thread.remove(&thread.id).unwrap_or_default();
    }
    Ok(())
}

fn decode_thread(row: &Row) -> Result<InlineCommentThread, StoreError> {
    let raw_status = row.text(5)?;
    let status = raw_status
        .parse::<InlineCommentStatus>()
        .map_err(|_| StoreError::Corrupt {
            column: "inline_comment_threads.status",
            reason: format!("`{raw_status}` is not a valid inline comment status"),
        })?;
    Ok(InlineCommentThread {
        id: row.id(0)?,
        workspace_id: row.id(1)?,
        container_id: row.id(2)?,
        block_id: row.id(3)?,
        anchor_quote: row.text(4)?,
        status,
        created_by: row.opt_id(6)?,
        resolved_by: row.opt_id(7)?,
        resolved_at: row.opt_time(8)?,
        created_at: row.time(9)?,
        updated_at: row.time(10)?,
        messages: Vec::new(),
        anchored: None,
    })
}

fn decode_message(row: &Row) -> Result<InlineCommentMessage, StoreError> {
    Ok(InlineCommentMessage {
        id: row.id(0)?,
        thread_id: row.id(1)?,
        author_id: row.opt_id(2)?,
        body: row.text(3)?,
        edited_at: row.opt_time(4)?,
        created_at: row.time(5)?,
        can_edit: false,
        can_delete: false,
    })
}
