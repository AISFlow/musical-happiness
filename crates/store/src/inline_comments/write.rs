//! Transactional writes for inline comment threads, messages, resolution transitions,
//! and `@mention` notification outbox enqueueing.

use fvoci_model::inline_comment::{
    CheckedInlineCommentMessage, CheckedNewInlineCommentThread, INLINE_COMMENT_CHARS_PER_BLOCK_MAX,
    INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX, INLINE_COMMENT_MESSAGES_PER_THREAD_MAX,
    INLINE_COMMENT_THREADS_PER_BLOCK_MAX, InlineCommentMessage, InlineCommentStatus,
    InlineCommentThread, extract_mention_handles,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::mentions::{Named, note_inline_mentions};
use super::{InlineCommentPlace, decode_message, fetch_thread};
use crate::Store;
use crate::db::{Id, LockRank, OptId, OptTime, RowLock, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// Atomically creates a new inline comment thread, its initial message, and any
    /// `@mention` outbox rows (excluding diaries, templates, and personal spaces).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block is missing, [`StoreError::Refused`]
    /// when the block already holds 300 threads, or [`StoreError::Database`] on SQL failure.
    pub async fn create_inline_comment_thread(
        &self,
        place: InlineCommentPlace<'_>,
        author_id: &str,
        new: &CheckedNewInlineCommentThread,
        now: i64,
    ) -> Result<InlineCommentThread, StoreError> {
        if !valid_place(place) || !is_id(author_id) {
            return Err(StoreError::not_found("block"));
        }
        self.transaction(async |scope| {
            lock_live_block(scope, place).await?;
            let existing = count_block_threads(scope, place.block_id).await?;
            if existing >= INLINE_COMMENT_THREADS_PER_BLOCK_MAX {
                let mut refused = Refusals::new();
                refused.refuse(
                    "threads",
                    RefusalReason::TooLong,
                    format!(
                        "a block holds at most {INLINE_COMMENT_THREADS_PER_BLOCK_MAX} inline comment threads"
                    ),
                );
                return Err(StoreError::Refused(refused));
            }
            check_block_budget(scope, place.block_id, None, &new.body).await?;
            let thread_id = new_id();
            let message_id = new_id();
            insert_thread_row(scope, place, &thread_id, author_id, &new.anchor_quote, now).await?;
            insert_message_row(scope, &message_id, &thread_id, author_id, &new.body, now).await?;
            let named = Named {
                ids: &new.mentioned_user_ids,
                handles: &new.mentioned_handles,
                before: &[],
            };
            note_inline_mentions(scope, place, author_id, named, now).await?;

            Ok(InlineCommentThread {
                id: thread_id.clone(),
                workspace_id: place.workspace_id.to_owned(),
                container_id: place.container_id.to_owned(),
                block_id: place.block_id.to_owned(),
                anchor_quote: new.anchor_quote.clone(),
                status: InlineCommentStatus::Open,
                created_by: Some(author_id.to_owned()),
                resolved_by: None,
                resolved_at: None,
                created_at: now,
                updated_at: now,
                messages: vec![InlineCommentMessage {
                    id: message_id,
                    thread_id,
                    author_id: Some(author_id.to_owned()),
                    body: new.body.clone(),
                    edited_at: None,
                    created_at: now,
                    can_edit: false,
                    can_delete: false,
                }],
                anchored: None,
            })
        })
        .await
    }

    /// Appends a reply message to `thread_id` and records any `@mention` outbox rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block or thread is missing,
    /// [`StoreError::Refused`] when the thread already holds 100 messages, or
    /// [`StoreError::Database`] on SQL failure.
    pub async fn add_inline_comment_message(
        &self,
        place: InlineCommentPlace<'_>,
        thread_id: &str,
        author_id: &str,
        new: &CheckedInlineCommentMessage,
        now: i64,
    ) -> Result<InlineCommentMessage, StoreError> {
        if !valid_place(place) || !is_id(thread_id) || !is_id(author_id) {
            return Err(StoreError::not_found("inline comment thread"));
        }
        self.transaction(async |scope| {
            lock_live_block(scope, place).await?;
            ensure_thread_exists(scope, place, thread_id).await?;
            if count_thread_messages(scope, thread_id).await?
                >= INLINE_COMMENT_MESSAGES_PER_THREAD_MAX
            {
                let mut refused = Refusals::new();
                refused.refuse(
                    "messages",
                    RefusalReason::TooLong,
                    format!(
                        "an inline comment thread holds at most {INLINE_COMMENT_MESSAGES_PER_THREAD_MAX} messages"
                    ),
                );
                return Err(StoreError::Refused(refused));
            }
            check_block_budget(scope, place.block_id, None, &new.body).await?;
            let message_id = new_id();
            insert_message_row(scope, &message_id, thread_id, author_id, &new.body, now).await?;
            touch_thread_updated_at(scope, thread_id, now).await?;
            let named = Named {
                ids: &new.mentioned_user_ids,
                handles: &new.mentioned_handles,
                before: &[],
            };
            note_inline_mentions(scope, place, author_id, named, now).await?;

            Ok(InlineCommentMessage {
                id: message_id,
                thread_id: thread_id.to_owned(),
                author_id: Some(author_id.to_owned()),
                body: new.body.clone(),
                edited_at: None,
                created_at: now,
                can_edit: false,
                can_delete: false,
            })
        })
        .await
    }

    /// Replaces the text of an inline comment message authored by `author_id` and records
    /// `edited_at = now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block, thread, or message does not exist,
    /// or [`StoreError::Database`] on SQL failure.
    pub async fn patch_inline_comment_message(
        &self,
        place: InlineCommentPlace<'_>,
        (thread_id, message_id): (&str, &str),
        author_id: &str,
        patch: &CheckedInlineCommentMessage,
        now: i64,
    ) -> Result<InlineCommentMessage, StoreError> {
        if !valid_place(place) || !is_id(thread_id) || !is_id(message_id) || !is_id(author_id) {
            return Err(StoreError::not_found("inline comment message"));
        }
        self.transaction(async |scope| {
            lock_live_block(scope, place).await?;
            ensure_thread_exists(scope, place, thread_id).await?;
            let mut before = scope.sql("SELECT body FROM inline_comment_messages WHERE id = ");
            before
                .bind(Id(message_id))
                .push_bind(" AND thread_id = ", Id(thread_id))
                .push_bind(" AND author_id = ", Id(author_id));
            let Some(before) = scope.first::<String>(before).await? else {
                return Err(StoreError::not_found("inline comment message"));
            };
            check_block_budget(scope, place.block_id, Some(message_id), &patch.body).await?;
            let mut sql = scope.sql("UPDATE inline_comment_messages SET body = ");
            sql.changing_no_access()
                .bind(patch.body.as_str())
                .push_bind(", edited_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(message_id))
                .push_bind(" AND thread_id = ", Id(thread_id))
                .push_bind(" AND author_id = ", Id(author_id))
                .push(" RETURNING id, thread_id, author_id, body, edited_at, created_at");
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Err(StoreError::not_found("inline comment message"));
            };
            touch_thread_updated_at(scope, thread_id, now).await?;
            let named = Named {
                ids: &patch.mentioned_user_ids,
                handles: &patch.mentioned_handles,
                before: &extract_mention_handles(&before),
            };
            note_inline_mentions(scope, place, author_id, named, now).await?;
            decode_message(&row)
        })
        .await
    }

    /// Deletes a message from `thread_id`; removes the thread itself if no messages remain.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn delete_inline_comment_message(
        &self,
        place: InlineCommentPlace<'_>,
        (thread_id, message_id): (&str, &str),
        now: i64,
    ) -> Result<bool, StoreError> {
        if !valid_place(place) || !is_id(thread_id) || !is_id(message_id) {
            return Ok(false);
        }
        self.transaction(async |scope| {
            match lock_live_block(scope, place).await {
                Ok(()) => {}
                Err(error) if error.is_not_found() => return Ok(false),
                Err(error) => return Err(error),
            }
            match ensure_thread_exists(scope, place, thread_id).await {
                Ok(()) => {}
                Err(error) if error.is_not_found() => return Ok(false),
                Err(error) => return Err(error),
            }
            let mut del = scope.sql("DELETE FROM inline_comment_messages WHERE id = ");
            del.changing_no_access()
                .bind(Id(message_id))
                .push_bind(" AND thread_id = ", Id(thread_id));
            if scope.execute(del).await? == 0 {
                return Ok(false);
            }
            if count_thread_messages(scope, thread_id).await? == 0 {
                let mut del_thread = scope.sql("DELETE FROM inline_comment_threads WHERE id = ");
                del_thread.changing_no_access().bind(Id(thread_id));
                scope.execute(del_thread).await?;
            } else {
                touch_thread_updated_at(scope, thread_id, now).await?;
            }
            Ok(true)
        })
        .await
    }

    /// Sets `thread_id` to `status` (`open` or `resolved`), returning the updated thread
    /// with its messages (idempotent when already in the requested status).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block or thread does not exist, or
    /// [`StoreError::Database`] on SQL failure.
    pub async fn set_inline_comment_thread_status(
        &self,
        place: InlineCommentPlace<'_>,
        thread_id: &str,
        status: InlineCommentStatus,
        actor_id: &str,
        now: i64,
    ) -> Result<InlineCommentThread, StoreError> {
        if !valid_place(place) || !is_id(thread_id) || !is_id(actor_id) {
            return Err(StoreError::not_found("inline comment thread"));
        }
        self.transaction(async |scope| {
            lock_live_block(scope, place).await?;
            let Some(current) =
                fetch_thread(scope, place.workspace_id, place.block_id, thread_id).await?
            else {
                return Err(StoreError::not_found("inline comment thread"));
            };
            if current.container_id != place.container_id {
                return Err(StoreError::not_found("inline comment thread"));
            }
            if current.status == status {
                return Ok(current);
            }
            let (resolved_by, resolved_at) = match status {
                InlineCommentStatus::Resolved => (Some(actor_id), Some(now)),
                InlineCommentStatus::Open => (None, None),
            };
            let mut update = scope.sql("UPDATE inline_comment_threads SET status = ");
            update
                .changing_no_access()
                .bind(status.as_str())
                .push_bind(", resolved_by = ", OptId(resolved_by.unwrap_or("")))
                .push_bind(", resolved_at = ", OptTime(resolved_at))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(thread_id));
            scope.execute(update).await?;
            Ok(InlineCommentThread {
                status,
                resolved_by: resolved_by.map(str::to_owned),
                resolved_at,
                updated_at: now,
                ..current
            })
        })
        .await
    }
}

fn valid_place(place: InlineCommentPlace<'_>) -> bool {
    is_id(place.workspace_id) && is_id(place.container_id) && is_id(place.block_id)
}

async fn insert_thread_row(
    scope: &mut Scope<'_>,
    place: InlineCommentPlace<'_>,
    thread_id: &str,
    author_id: &str,
    anchor_quote: &str,
    now: i64,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "INSERT INTO inline_comment_threads \
         (id, org_id, workspace_id, container_id, block_id, anchor_quote, status, \
          created_by, resolved_by, resolved_at, created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(thread_id))
        .push_bind(", ", org)
        .push_bind(", ", Id(place.workspace_id))
        .push_bind(", ", Id(place.container_id))
        .push_bind(", ", Id(place.block_id))
        .push_bind(", ", anchor_quote)
        .push_bind(", ", InlineCommentStatus::Open.as_str())
        .push_bind(", ", Id(author_id))
        .push(", NULL, NULL")
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn insert_message_row(
    scope: &mut Scope<'_>,
    message_id: &str,
    thread_id: &str,
    author_id: &str,
    body: &str,
    now: i64,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    let mut sql = scope.sql(
        "INSERT INTO inline_comment_messages \
         (id, org_id, thread_id, author_id, body, edited_at, created_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(message_id))
        .push_bind(", ", org)
        .push_bind(", ", Id(thread_id))
        .push_bind(", ", Id(author_id))
        .push_bind(", ", body)
        .push(", NULL")
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn lock_live_block(
    scope: &mut Scope<'_>,
    place: InlineCommentPlace<'_>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM blocks WHERE id = ");
    sql.bind(Id(place.block_id))
        .push_bind(" AND container_id = ", Id(place.container_id));
    sql.push_lock(scope.row_lock(LockRank::Block, place.block_id, RowLock::NoKeyUpdate));
    if scope.fetch_optional(sql).await?.is_none() {
        return Err(StoreError::not_found("block"));
    }
    Ok(())
}

async fn ensure_thread_exists(
    scope: &mut Scope<'_>,
    place: InlineCommentPlace<'_>,
    thread_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM inline_comment_threads WHERE id = ");
    sql.bind(Id(thread_id))
        .push_bind(" AND block_id = ", Id(place.block_id))
        .push_bind(" AND container_id = ", Id(place.container_id))
        .push_bind(" AND workspace_id = ", Id(place.workspace_id));
    if scope.fetch_optional(sql).await?.is_none() {
        return Err(StoreError::not_found("inline comment thread"));
    }
    Ok(())
}

/// Refuses a message of `body` that would take the messages of all threads of the block
/// past [`INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX`] or their text past
/// [`INLINE_COMMENT_CHARS_PER_BLOCK_MAX`], so that what lists them stays bounded. An edit
/// counts in place of the message it replaces (`replacing`). The block is held.
async fn check_block_budget(
    scope: &mut Scope<'_>,
    block_id: &str,
    replacing: Option<&str>,
    body: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT count(m.id), coalesce(sum(char_length(m.body)), 0)::bigint \
         FROM inline_comment_messages AS m JOIN inline_comment_threads AS t \
         ON t.id = m.thread_id",
    );
    sql.push(&scope.same_organization(&[("t", "m")]))
        .push_bind(" WHERE t.block_id = ", Id(block_id));
    if let Some(message_id) = replacing {
        sql.push_bind(" AND m.id <> ", Id(message_id));
    }
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let held = usize::try_from(row.int(0)?).unwrap_or(usize::MAX);
    let held_chars = usize::try_from(row.int(1)?).unwrap_or(usize::MAX);
    let mut refused = Refusals::new();
    if held.saturating_add(1) > INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX {
        refused.refuse(
            "messages",
            RefusalReason::TooLong,
            format!(
                "the threads of a block hold at most {INLINE_COMMENT_MESSAGES_PER_BLOCK_MAX} messages"
            ),
        );
    } else if held_chars.saturating_add(body.chars().count()) > INLINE_COMMENT_CHARS_PER_BLOCK_MAX {
        refused.refuse(
            "body",
            RefusalReason::TooLong,
            format!(
                "the threads of a block hold at most {INLINE_COMMENT_CHARS_PER_BLOCK_MAX} characters"
            ),
        );
    }
    refused.into_result().map_err(StoreError::Refused)
}

async fn count_block_threads(scope: &mut Scope<'_>, block_id: &str) -> Result<usize, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*) FROM inline_comment_threads WHERE block_id = ");
    sql.bind(Id(block_id));
    let raw = scope.first::<i64>(sql).await?.unwrap_or(0);
    Ok(usize::try_from(raw).unwrap_or(usize::MAX))
}

async fn count_thread_messages(
    scope: &mut Scope<'_>,
    thread_id: &str,
) -> Result<usize, StoreError> {
    let mut sql = scope.sql("SELECT COUNT(*) FROM inline_comment_messages WHERE thread_id = ");
    sql.bind(Id(thread_id));
    let raw = scope.first::<i64>(sql).await?.unwrap_or(0);
    Ok(usize::try_from(raw).unwrap_or(usize::MAX))
}

async fn touch_thread_updated_at(
    scope: &mut Scope<'_>,
    thread_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE inline_comment_threads SET updated_at = ");
    sql.changing_no_access()
        .bind(Time(now))
        .push_bind(" WHERE id = ", Id(thread_id));
    scope.execute(sql).await?;
    Ok(())
}
