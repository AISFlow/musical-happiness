//! Where the requesting user's own records are for their download: the containers of a
//! workspace that hold something they made or wrote, and the inline comments they wrote
//! in one of them.

use fvoci_model::{BlockType, Container, ContainerKinds};
use serde::Serialize;

use crate::Store;
use crate::container_kinds;
use crate::containers::{CONTAINER_SELECT_B, OLDEST_CONTAINER_FIRST, fetch_containers};
use crate::db::Id;
use crate::error::StoreError;

/// The types of the blocks the download writes of their writer: a block of another type
/// (a view, an attachment) is no reason to walk its container.
const WRITTEN_TYPES: [BlockType; 7] = [
    BlockType::Card,
    BlockType::Page,
    BlockType::Entry,
    BlockType::JournalEntry,
    BlockType::Chapter,
    BlockType::Unit,
    BlockType::Comment,
];

/// One message the user wrote in an inline comment thread, without the text the thread
/// quotes, which is the commented block's and may be another person's writing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedInlineComment {
    /// The message's identifier.
    pub id: String,
    /// The thread it is in.
    pub thread_id: String,
    /// The block the thread is on.
    pub block_id: String,
    /// What the user wrote.
    pub body: String,
    /// When it was written, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, if it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<i64>,
}

impl Store {
    /// The live containers of the workspace `workspace_id`, of `kinds`, that hold the
    /// user `user_id`'s own records: those they made, and those that hold a block of a
    /// type the download writes, or an inline comment message, that they wrote. Whether
    /// they may still read the container is not asked: what they wrote is theirs.
    /// Templates are left out. Oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn own_record_containers(
        &self,
        user_id: &str,
        workspace_id: &str,
        kinds: ContainerKinds,
    ) -> Result<Vec<Container>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                CONTAINER_SELECT_B,
                " FROM containers AS b WHERE b.workspace_id = ",
            ]);
            sql.bind(Id(workspace_id))
                .push_bind(" AND b.is_template = ", false);
            container_kinds::push_kinds(&mut sql, "b.kind", kinds);
            // Each list starts at the writer's own rows (`blocks_created_by_idx`,
            // `inline_comment_messages_author_idx`): what others wrote is not read.
            sql.push_bind(" AND (b.created_by = ", Id(user_id))
                .push_bind(
                    " OR b.id IN (SELECT container_id FROM blocks WHERE created_by = ",
                    Id(user_id),
                )
                .push(" AND type IN (")
                .bind_list(WRITTEN_TYPES.iter().map(|kind| kind.as_str()))
                .push_bind(
                    ")) OR b.id IN (SELECT t.container_id FROM inline_comment_messages AS m \
                     JOIN inline_comment_threads AS t ON t.org_id = m.org_id \
                     AND t.id = m.thread_id WHERE m.author_id = ",
                    Id(user_id),
                )
                .push("))")
                .push(OLDEST_CONTAINER_FIRST);
            fetch_containers(scope, sql).await
        })
        .await
    }

    /// Whether the container `container_id` is live in the workspace `workspace_id`:
    /// neither in the trash, nor gone, nor moved to another workspace.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn container_is_live(
        &self,
        container_id: &str,
        workspace_id: &str,
    ) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT 1 FROM containers WHERE id = ");
            sql.bind(Id(container_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id));
            Ok(scope.fetch_optional(sql).await?.is_some())
        })
        .await
    }

    /// Reads one keyset-paginated page of the inline comment messages the user wrote on
    /// the live blocks of the container `container_id`, after the message `after_id`,
    /// by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidId`] on failure.
    pub async fn export_user_inline_comments_page(
        &self,
        user_id: &str,
        container_id: &str,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<ExportedInlineComment>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT m.id, t.id, t.block_id, m.body, m.created_at, m.edited_at \
                 FROM inline_comment_messages AS m \
                 JOIN inline_comment_threads AS t ON t.org_id = m.org_id AND t.id = m.thread_id \
                 WHERE EXISTS (SELECT 1 FROM blocks WHERE blocks.id = t.block_id) \
                 AND m.author_id = ",
            );
            sql.bind(Id(user_id))
                .push_bind(" AND t.container_id = ", Id(container_id));
            if let Some(cursor) = after_id {
                sql.push_bind(" AND m.id > ", Id(cursor));
            }
            sql.push_bind(" ORDER BY m.id ASC LIMIT ", limit.clamp(1, 500));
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
                });
            }
            Ok(out)
        })
        .await
    }
}
