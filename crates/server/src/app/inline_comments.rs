//! Anchored inline text-range comment threads on Wiki pages, Board cards, and Course units.
//!
//! Every operation enters through a container-kind-restricted [`App`] handle
//! (`ContainerKinds::LINKED`: boards, wikis, and courses; diaries are never reachable),
//! verifies block visibility and container permissions via [`Reached::require_through`],
//! and delegates atomic persistence and `@mention` outbox writes to [`fvoci_store::Store`].
//! Each write tells the readers of the block's container `inlineThreadsChanged`. A new
//! thread's `anchor` is marked in the body by the server ([`crate::collab::Collab::anchor`]).

use fvoci_model::BlockType;
use fvoci_model::inline_comment::{
    CheckedInlineCommentAnchor, InlineCommentMessage, InlineCommentMessagePatch,
    InlineCommentStatus, InlineCommentStatusFilter, InlineCommentThread, NewInlineCommentMessage,
    NewInlineCommentThread,
};
use fvoci_store::inline_comments::InlineCommentPlace;

use super::{App, Reached};
use crate::auth::now_millis;
use crate::collab::CommentAnchor;
use crate::error::{AppError, OrMissing};
use crate::permissions::{self, ContainerPermission, Grant};

/// Block types that may carry inline text-range comment threads.
const INLINE_COMMENT_BLOCKS: [BlockType; 3] = [BlockType::Page, BlockType::Card, BlockType::Unit];

/// What reading the inline threads of a block needs, and the refusal without it.
const TO_VIEW: (ContainerPermission, &str) = (
    ContainerPermission::View,
    "access denied to view inline comments on this block",
);
/// What writing in the inline threads of a block needs, and the refusal without it.
const TO_COMMENT: (ContainerPermission, &str) = (
    ContainerPermission::CommentCards,
    "access denied to comment on this block",
);
const EDIT_OTHERS_DENIED: &str = "only the author may edit an inline comment message";
const DELETE_OTHERS_DENIED: &str = "access denied to delete other users' inline comments";
const STATUS_DENIED: &str =
    "only the thread author or a container editor may resolve or reopen an inline comment thread";

impl App {
    /// Lists inline comment threads on `block_id` in `workspace_id` filtered by `filter`.
    ///
    /// # Errors
    ///
    /// Returns 404 when the block does not exist, is in a diary or another workspace, or
    /// is unreadable; 403 when visible without [`ContainerPermission::View`]; or store errors.
    pub async fn list_inline_comment_threads(
        &self,
        workspace_id: &str,
        user_id: &str,
        block_id: &str,
        filter: InlineCommentStatusFilter,
    ) -> Result<Vec<InlineCommentThread>, AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_VIEW)
            .await?;
        let mut threads = self
            .store()
            .list_inline_comment_threads(workspace_id, &block.id, filter)
            .await?;
        let grant = on.grant();
        for thread in &mut threads {
            stamp_thread(grant, user_id, thread);
        }
        Ok(threads)
    }

    /// Creates a new inline comment thread and its initial message on `block_id`.
    ///
    /// Commenters (without full edit permission) are explicitly allowed via
    /// [`ContainerPermission::CommentCards`].
    ///
    /// # Errors
    ///
    /// Returns 404 if unreadable/missing, 403 if lacking comment permission, 400 on
    /// invalid input or reaching the 300-thread cap, or store errors.
    pub async fn create_inline_comment_thread(
        &self,
        workspace_id: &str,
        user_id: &str,
        block_id: &str,
        decode: impl FnOnce() -> Result<NewInlineCommentThread, AppError>,
    ) -> Result<InlineCommentThread, AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_COMMENT)
            .await?;
        let checked = decode()?.check_request()?;
        let place = InlineCommentPlace {
            workspace_id,
            container_id: &block.container_id,
            block_id: &block.id,
        };
        let mut thread = self
            .store()
            .create_inline_comment_thread(place, user_id, &checked, now_millis())
            .await?;
        if let Some(anchor) = &checked.anchor {
            thread.anchored = Some(self.anchor_thread(user_id, &thread, anchor).await);
        }
        stamp_thread(on.grant(), user_id, &mut thread);
        self.announce_inline_threads(workspace_id, &block);
        Ok(thread)
    }

    /// Marks the text a new thread quotes with it, for a writer whose editor may not
    /// write in the body (a commenter): whether it did. The thread is there either way,
    /// so what fails is logged, not answered.
    async fn anchor_thread(
        &self,
        user_id: &str,
        thread: &InlineCommentThread,
        anchor: &CheckedInlineCommentAnchor,
    ) -> bool {
        let at = CommentAnchor {
            start: &anchor.start,
            end: &anchor.end,
            thread_id: &thread.id,
            quote: &thread.anchor_quote,
        };
        self.collab()
            .anchor(self, &thread.block_id, user_id, at)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, thread_id = thread.id, "an inline thread was not anchored");
                false
            })
    }

    /// Appends a reply message to `thread_id` on `block_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the block or thread is missing, 403 if lacking comment permission,
    /// 400 on invalid input or reaching the 100-message cap, or store errors.
    pub async fn create_inline_comment_message(
        &self,
        workspace_id: &str,
        user_id: &str,
        block_id: &str,
        thread_id: &str,
        decode: impl FnOnce() -> Result<NewInlineCommentMessage, AppError>,
    ) -> Result<InlineCommentMessage, AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_COMMENT)
            .await?;
        let checked = decode()?.check_request()?;
        let place = InlineCommentPlace {
            workspace_id,
            container_id: &block.container_id,
            block_id: &block.id,
        };
        let mut message = self
            .store()
            .add_inline_comment_message(place, thread_id, user_id, &checked, now_millis())
            .await?;
        stamp_message(on.grant(), user_id, &mut message);
        self.announce_inline_threads(workspace_id, &block);
        Ok(message)
    }

    /// Edits an existing inline comment message (author only).
    ///
    /// # Errors
    ///
    /// Returns 404 if the block, thread, or message is missing, 403 if the caller lacks
    /// comment permission or is not the author, 400 on invalid body, or store errors.
    pub async fn patch_inline_comment_message(
        &self,
        workspace_id: &str,
        user_id: &str,
        (block_id, thread_id, message_id): (&str, &str, &str),
        decode: impl FnOnce() -> Result<InlineCommentMessagePatch, AppError>,
    ) -> Result<InlineCommentMessage, AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_COMMENT)
            .await?;
        let existing = self
            .store()
            .get_inline_comment_message(workspace_id, &block.id, thread_id, message_id)
            .await?
            .ok_or_else(|| AppError::not_found("inline comment message"))?;
        if !permissions::can_edit_inline_comment(on.grant(), user_id, existing.author_id.as_deref())
        {
            return Err(AppError::forbidden(EDIT_OTHERS_DENIED));
        }
        let checked = decode()?.check_request()?;
        let place = InlineCommentPlace {
            workspace_id,
            container_id: &block.container_id,
            block_id: &block.id,
        };
        let mut message = self
            .store()
            .patch_inline_comment_message(
                place,
                (thread_id, message_id),
                user_id,
                &checked,
                now_millis(),
            )
            .await?;
        stamp_message(on.grant(), user_id, &mut message);
        self.announce_inline_threads(workspace_id, &block);
        Ok(message)
    }

    /// Deletes an inline comment message (author or container admin).
    ///
    /// # Errors
    ///
    /// Returns 404 if the block, thread, or message is missing, 403 if the caller is
    /// neither the author nor a container admin, or store errors.
    pub async fn delete_inline_comment_message(
        &self,
        workspace_id: &str,
        user_id: &str,
        (block_id, thread_id, message_id): (&str, &str, &str),
    ) -> Result<(), AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_COMMENT)
            .await?;
        let existing = self
            .store()
            .get_inline_comment_message(workspace_id, &block.id, thread_id, message_id)
            .await?
            .ok_or_else(|| AppError::not_found("inline comment message"))?;
        if !permissions::can_delete_inline_comment(
            on.grant(),
            user_id,
            existing.author_id.as_deref(),
        ) {
            return Err(AppError::forbidden(DELETE_OTHERS_DENIED));
        }
        let place = InlineCommentPlace {
            workspace_id,
            container_id: &block.container_id,
            block_id: &block.id,
        };
        let removed = self
            .store()
            .delete_inline_comment_message(place, (thread_id, message_id), now_millis())
            .await?;
        if !removed {
            return Err(AppError::not_found("inline comment message"));
        }
        self.announce_inline_threads(workspace_id, &block);
        Ok(())
    }

    /// Resolves or reopens an inline comment thread (thread author or container editor/admin).
    ///
    /// # Errors
    ///
    /// Returns 404 if the block or thread is missing, 403 if the caller is neither the
    /// thread author nor a container editor/admin, or store errors.
    pub async fn set_inline_comment_thread_status(
        &self,
        workspace_id: &str,
        user_id: &str,
        (block_id, thread_id): (&str, &str),
        status: InlineCommentStatus,
    ) -> Result<InlineCommentThread, AppError> {
        let (on, block) = self
            .reach_inline_block(workspace_id, user_id, block_id, TO_COMMENT)
            .await?;
        let thread = self
            .store()
            .get_inline_comment_thread(workspace_id, &block.id, thread_id)
            .await?
            .ok_or_else(|| AppError::not_found("inline comment thread"))?;
        let is_author = thread.created_by.as_deref() == Some(user_id);
        let is_editor_or_admin = on.grant().allows(ContainerPermission::ManageCards);
        if !is_author && !is_editor_or_admin {
            return Err(AppError::forbidden(STATUS_DENIED));
        }
        let place = InlineCommentPlace {
            workspace_id,
            container_id: &block.container_id,
            block_id: &block.id,
        };
        let mut thread = self
            .store()
            .set_inline_comment_thread_status(place, thread_id, status, user_id, now_millis())
            .await?;
        stamp_thread(on.grant(), user_id, &mut thread);
        self.announce_inline_threads(workspace_id, &block);
        Ok(thread)
    }

    /// Tells the members of the block's container, in the background, that its inline
    /// comment threads changed (`inlineThreadsChanged`): they read them again.
    fn announce_inline_threads(&self, workspace_id: &str, block: &fvoci_model::Block) {
        let app = self.clone();
        let workspace_id = workspace_id.to_owned();
        let (container_id, block_id) = (block.container_id.clone(), block.id.clone());
        self.spawn_background(async move {
            app.ws()
                .broadcast_inline_threads_change(&workspace_id, &container_id, &block_id)
                .await;
        });
    }

    async fn reach_inline_block(
        &self,
        workspace_id: &str,
        user_id: &str,
        block_id: &str,
        (permission, denial): (ContainerPermission, &str),
    ) -> Result<(Reached, fvoci_model::Block), AppError> {
        let Some(block) = self.block(block_id).await.found()? else {
            return Err(AppError::not_found("block"));
        };
        // A board's card template is no card anybody reads: it takes no thread.
        if !INLINE_COMMENT_BLOCKS.contains(&block.block_type) || block.is_template() {
            return Err(AppError::not_found("block"));
        }
        let on = self.reach(user_id, &block.container_id).await?;
        let container = on.require_through(permission, denial, "block")?;
        if container.is_builtin || container.workspace_id != workspace_id {
            return Err(AppError::not_found("block"));
        }
        Ok((on, block))
    }
}

fn stamp_message(grant: Grant, user_id: &str, message: &mut InlineCommentMessage) {
    let author = message.author_id.as_deref();
    message.can_edit = permissions::can_edit_inline_comment(grant, user_id, author);
    message.can_delete = permissions::can_delete_inline_comment(grant, user_id, author);
}

fn stamp_thread(grant: Grant, user_id: &str, thread: &mut InlineCommentThread) {
    for message in &mut thread.messages {
        stamp_message(grant, user_id, message);
    }
}
