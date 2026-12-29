//! Blocks: reading and changing them, and telling websocket listeners and webhooks.

use fvoci_model::{Block, BlockType, CommentVersion};
use fvoci_store::{BlockFilter, DeletedBlock};

use super::changes::Changes;
use super::{App, ListPage};
use crate::error::{AppError, OrMissing};

use writes::besides;
pub(super) use writes::cards_made_after;

mod patch;
mod writes;

/// The target of this module's log events. An event written in a module below names it,
/// and so is logged under this module, as one written here is.
const LOG_TARGET: &str = module_path!();

/// Whether the people a change to a block newly names (those its body mentions, those
/// a card is given to) are told of it. A client that writes again what was said before
/// (a copy, a change taken back or made again, via `disableNotify`) suppresses it while
/// its writer watches what it writes new all the same ([`Self::Suppress`]).
///
/// Websocket broadcasts and webhooks are not notifications: they happen either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChangeNotification {
    /// Report the change.
    #[default]
    Send,
    /// Do not report the change (`disableNotify`): tell nobody, while the writer still
    /// watches newly written cards, pages or comments.
    Suppress,
}

/// What happened to a block, as the notification service names it.
#[derive(Debug, Clone, Copy)]
pub(super) enum ChangeAction {
    Add,
    Update,
    Delete,
}

impl ChangeAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

impl App {
    /// The database for a write of blocks that tells of itself as `notification`
    /// says: one that is suppressed tells nobody whom it newly names. A handle an
    /// agent writes through ([`App::writing_for`]) tells of the write as the agent's.
    pub(super) fn store_telling(&self, notification: ChangeNotification) -> fvoci_store::Store {
        let store = match &self.reach.agent {
            Some(delegation) => self.store().by_agent(delegation.by_agent()),
            None => self.store().clone(),
        };
        match notification {
            ChangeNotification::Send => store,
            ChangeNotification::Suppress => store.quietly(),
        }
    }

    /// Returns the blocks of a board, optionally only those with the given parent or of
    /// the given type, in no particular order.
    ///
    /// An empty board identifier finds nothing.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn blocks(
        &self,
        container_id: &str,
        parent_id: Option<&str>,
        block_type: Option<&BlockType>,
    ) -> Result<Vec<Block>, AppError> {
        if container_id.is_empty() {
            return Ok(Vec::new());
        }
        let mut filter = BlockFilter::container(container_id);
        if let Some(parent_id) = parent_id {
            filter = filter.with_parent(parent_id);
        }
        if let Some(&block_type) = block_type {
            filter = filter.with_type(block_type);
        }
        Ok(self.store().get_blocks(&filter).await?)
    }

    /// Returns one page of the blocks of `block_type` right below `parent_id` on the
    /// board, oldest first: as many as `page` says, never every one at once.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn child_blocks_page(
        &self,
        container_id: &str,
        parent_id: &str,
        block_type: BlockType,
        page: ListPage,
    ) -> Result<Vec<Block>, AppError> {
        let filter = BlockFilter {
            paging: Some(page.paging()),
            ..BlockFilter::container(container_id)
                .with_parent(parent_id)
                .with_type(block_type)
        };
        Ok(self.store().get_blocks(&filter).await?)
    }

    /// Returns all blocks of a board, in no particular order.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the query fails.
    pub async fn blocks_for_container(&self, container_id: &str) -> Result<Vec<Block>, AppError> {
        Ok(self
            .store()
            .get_blocks(&BlockFilter::container(container_id))
            .await?)
    }

    /// Returns the block with the given identifier: only a block of a board of the kinds
    /// the handle reaches ([`App::reaching`]) and, for a handle of one workspace
    /// ([`App::in_workspace`]), of that workspace or of a built-in template.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if there is no such block.
    pub async fn block(&self, block_id: &str) -> Result<Block, AppError> {
        // The handle finds the blocks of the boards it reaches only, in the one read.
        let found = self
            .store()
            .get_block_within(block_id, self.reach.workspace.as_deref(), self.reach.kinds)
            .await;
        found.or_missing("block")
    }

    /// Returns the block of the board of this type, as [`App::block`] reaches it: a
    /// block of another board, or of another type, is as missing as one that does not
    /// exist, since the path names the board and what it holds.
    ///
    /// # Errors
    ///
    /// Returns a not-found error naming the type if the board has no such block.
    pub async fn block_of_board(
        &self,
        board_id: &str,
        block_id: &str,
        block_type: BlockType,
    ) -> Result<Block, AppError> {
        let block = self.block(block_id).await.or_missing(block_type.as_str())?;
        if block.container_id == board_id && block.block_type == block_type {
            Ok(block)
        } else {
            Err(AppError::not_found(block_type.as_str()))
        }
    }

    /// Brings a block of the board of this type back from the trash, as
    /// [`App::undelete_block`] does, where it went on its own: a block that went there
    /// with another (an attachment with its card) comes back with that one. With
    /// `parent_id`, only a block that was below that block.
    ///
    /// # Errors
    ///
    /// Returns a not-found error naming the type unless the trash has such a deletion of
    /// the block, and the errors of [`App::undelete_block`].
    pub(super) async fn undelete_block_of_board(
        &self,
        board_id: &str,
        block_id: &str,
        block_type: BlockType,
        parent_id: Option<&str>,
        user_id: &str,
    ) -> Result<Block, AppError> {
        let deletion = self.deletion(block_id).await?;
        let deleted_alone = deletion.first().is_some_and(|top| {
            top.id == block_id
                && top.container_id == board_id
                && top.block_type == block_type
                && parent_id.is_none_or(|parent_id| top.parent_id == parent_id)
        });
        if !deleted_alone {
            return Err(AppError::not_found(block_type.as_str()));
        }
        self.undelete_block(block_id, user_id).await
    }

    /// Coordinates a block write with active collaborative rooms: when
    /// `whole_body_cards` is empty, runs under structure barriers on `containers`;
    /// otherwise runs via [`crate::collab::Collab::write_whole`].
    pub(crate) async fn write_blocks<T, F, Fut>(
        &self,
        containers: Vec<String>,
        whole_body_cards: Vec<(String, String)>,
        write: F,
    ) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        if whole_body_cards.is_empty() {
            let _structure = self
                .collab()
                .changing_structures(self, containers.iter().map(String::as_str))
                .await;
            write(self.clone()).await
        } else {
            self.collab()
                .write_whole(self, whole_body_cards, write)
                .await
        }
    }

    /// Returns a block that is in the trash, or `None` if no block of that identifier
    /// is there.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deleted_block(&self, block_id: &str) -> Result<Option<DeletedBlock>, AppError> {
        self.store().get_deleted_block(block_id).await.found()
    }

    /// Returns the blocks of the deletion a block of the trash went with, which restoring
    /// the block restores together: the one that was deleted first, then those it took
    /// along. Empty if no block of that identifier is there.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deletion(&self, block_id: &str) -> Result<Vec<Block>, AppError> {
        Ok(self
            .store()
            .get_deletion(block_id)
            .await
            .found()?
            .unwrap_or_default())
    }

    /// Returns who deleted a block of the trash: the user whose deletion put it there,
    /// empty if nobody's did or it is not there.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deleted_by(&self, block_id: &str) -> Result<String, AppError> {
        let deleted = self.store().get_deleted_block(block_id).await.found()?;
        Ok(deleted.map_or_default(|deleted| deleted.deleted_by))
    }

    /// Returns the blocks below a block, at any depth: what deleting it takes along.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the blocks cannot be read.
    pub async fn blocks_below(&self, block_id: &str) -> Result<Vec<Block>, AppError> {
        Ok(self.store().get_blocks_below(block_id).await?)
    }

    /// Returns the earlier versions of a comment's body, the first first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if they cannot be read.
    pub async fn comment_versions(&self, block_id: &str) -> Result<Vec<CommentVersion>, AppError> {
        Ok(self.store().get_comment_versions(block_id).await?)
    }

    /// Restores a block from the trash, with everything that was deleted along with
    /// it, and returns the block; websocket listeners and webhooks are told in the
    /// background for every restored block. A top-level card in the deletion whose parent
    /// card is no longer live is re-rooted to the top level.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the block is not in the trash or has nothing to
    /// come back to: its board, or (for non-card blocks) the block it was on, does not
    /// exist. Returns a conflict error if a card cannot be restored under its live parent
    /// (for example, because the parent became a template or the subtree would exceed
    /// [`fvoci_model::MAX_CARD_DEPTH`]).
    pub(super) async fn undelete_block(
        &self,
        block_id: &str,
        modified_by: &str,
    ) -> Result<Block, AppError> {
        let Some(container_id) = self.store().find_any_block_container_id(block_id).await? else {
            return Err(AppError::not_found("block"));
        };
        let restored = {
            let _structure = self.collab().changing_structure(self, &container_id).await;
            self.store()
                .undelete_block_family(block_id, modified_by)
                .await
        };
        let restored = restored.or_missing("block")?;
        let block = restored
            .iter()
            .find(|each| each.id == block_id)
            .cloned()
            .ok_or_else(|| AppError::not_found("block"))?;
        let container = self.store().get_container(&block.container_id).await?;
        // An undeletion is always reported; there is no flag for it.
        log_notification(ChangeNotification::Send, ChangeAction::Add, block_id);
        // The block, and the cards that came back with it.
        let told = restored
            .into_iter()
            .filter(|each| each.id == block_id || each.block_type == BlockType::Card);
        self.tell(Changes::in_workspace(&container.workspace_id).changed(told));
        Ok(block)
    }
}

/// Logs a debug notification line for a block change event when enabled.
pub(super) fn log_notification(
    notification: ChangeNotification,
    action: ChangeAction,
    block_id: &str,
) {
    if notification == ChangeNotification::Send {
        tracing::debug!(action = action.as_str(), block_id, "Block change event");
    }
}
