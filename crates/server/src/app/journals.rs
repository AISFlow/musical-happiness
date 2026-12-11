//! Journals: reverse-chronological multi-entry logbooks (`ContainerKind::Journal`,
//! `BlockType::JournalEntry`), creatable in both personal spaces and shared workspaces.

use fvoci_model::journal::{
    DeletedJournalEntry, ENTRIES_PER_JOURNAL, JOURNAL_TAGS_SUMMARY_MAX, JournalEntriesPage,
    JournalEntry, JournalTagCount, ValidatedJournalEntryPatch, ValidatedNewJournalEntry,
};
use fvoci_model::{Block, BlockError, BlockType, Container};
use fvoci_store::ByAgent;
use fvoci_store::journals::JournalEntryFilter;

use super::blocks::{ChangeAction, ChangeNotification, log_notification};
use super::body_markdown::MarkdownReader;
use super::list_page::ListPage;
use super::{App, Changes, Reached};
use crate::collab::{Deletion, OverEditors};
use crate::error::{AppError, OrMissing};
use crate::permissions::ContainerPermission;

/// Refusal when caller cannot create a journal entry.
pub(crate) const CREATE_JOURNAL_ENTRY_DENIED: &str = "access denied to create journal entry";
/// Refusal when caller cannot update a journal entry.
pub(crate) const PATCH_JOURNAL_ENTRY_DENIED: &str = "access denied to patch journal entry";
/// Refusal when caller cannot delete a journal entry.
pub(crate) const DELETE_JOURNAL_ENTRY_DENIED: &str = "access denied to delete journal entry";
/// Refusal when caller cannot list a journal's trash.
pub(crate) const JOURNAL_TRASH_DENIED: &str = "access denied to the trash of the journal";
/// Refusal when caller cannot restore a journal entry.
pub(crate) const UNDELETE_JOURNAL_ENTRY_DENIED: &str = "access denied to undelete journal entry";

/// Checks that the caller may write in the journal or diary `on` reached, refusing in
/// `denial`, and that `entry`, which the request found by its identifier, is an entry of
/// it: a block of the type `kind`.
pub(super) fn writing_entry<'on>(
    on: &'on Reached,
    (entry, kind): (&Block, BlockType),
    denial: &str,
) -> Result<&'on Container, AppError> {
    let container = on.require(ContainerPermission::ManageCards, denial)?;
    if on.holds(entry) && entry.block_type == kind {
        Ok(container)
    } else {
        Err(AppError::not_found("entry"))
    }
}

impl App {
    /// Returns a live [`BlockType::JournalEntry`] belonging to `journal_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the block does not exist, is in the trash, or belongs to another
    /// container/type.
    pub async fn journal_entry_of(
        &self,
        journal_id: &str,
        entry_id: &str,
    ) -> Result<Block, AppError> {
        const WHAT: &str = "entry";
        let block = self.block(entry_id).await.or_missing(WHAT)?;
        if block.container_id == journal_id && block.block_type == BlockType::JournalEntry {
            Ok(block)
        } else {
            Err(AppError::not_found(WHAT))
        }
    }

    /// Creates a new entry on the journal `on` reached and broadcasts it to workspace
    /// listeners.
    ///
    /// # Errors
    ///
    /// Returns 403 if caller lacks edit rights, 400 if body files are missing or the
    /// journal is full, or store errors.
    pub async fn create_journal_entry(
        &self,
        on: &Reached,
        new: ValidatedNewJournalEntry,
    ) -> Result<JournalEntry, AppError> {
        let journal = on.require(
            ContainerPermission::ManageCards,
            CREATE_JOURNAL_ENTRY_DENIED,
        )?;
        let (journal_id, user_id) = (on.container_id(), on.user_id());
        if let Some(body) = new.body.as_ref() {
            self.check_body_files(journal_id, Some(body)).await?;
        }
        let written = {
            let _structure = self.collab().changing_structure(self, journal_id).await;
            self.store_telling(ChangeNotification::Send)
                .create_journal_entry(journal_id, new, ENTRIES_PER_JOURNAL, user_id)
                .await?
        };
        log_notification(ChangeNotification::Send, ChangeAction::Add, &written.id);
        self.tell(Changes::in_workspace(&journal.workspace_id).changed([written.clone()]));
        Ok(JournalEntry::from(written))
    }

    /// Returns one keyset-paginated page of live entries in `journal_id`.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn list_journal_entries(
        &self,
        journal_id: &str,
        filter: &JournalEntryFilter<'_>,
    ) -> Result<JournalEntriesPage, AppError> {
        Ok(self
            .store()
            .list_journal_entries(journal_id, filter)
            .await?)
    }

    /// Returns distinct normalized tags used in `journal_id`, ordered by frequency.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn list_journal_tags(
        &self,
        journal_id: &str,
    ) -> Result<Vec<JournalTagCount>, AppError> {
        Ok(self
            .store()
            .list_journal_tags(journal_id, JOURNAL_TAGS_SUMMARY_MAX)
            .await?)
    }

    /// Applies `patch` to `entry`, coordinating with any open collaborative room when the
    /// body changes, and broadcasts the updated block.
    ///
    /// # Errors
    ///
    /// Returns 403 if caller lacks edit rights, 404 if the entry is not on this journal,
    /// 400 on invalid files/body, 409 on stale `readAt`, or store errors.
    pub async fn patch_journal_entry(
        &self,
        on: &Reached,
        entry: &Block,
        patch: &ValidatedJournalEntryPatch,
        notification: ChangeNotification,
        agent: Option<ByAgent<'_>>,
    ) -> Result<Block, AppError> {
        let container = writing_entry(
            on,
            (entry, BlockType::JournalEntry),
            PATCH_JOURNAL_ENTRY_DENIED,
        )?;
        let (journal_id, entry_id, modified_by) =
            (on.container_id(), entry.id.as_str(), on.user_id());
        if let Some(body) = patch.body.new_body() {
            self.check_body_files(journal_id, Some(body)).await?;
        } else if let Some(extra) = patch.append_body.as_ref()
            && !self.has_body_files(journal_id, Some(extra)).await?
        {
            return Err(
                AppError::bad_request(BlockError::BodyFileNotOfContainer).with_field("appendBody")
            );
        }
        let body_field = if patch.append_body.is_some() {
            "appendBody"
        } else {
            "body"
        };
        let patched = if patch.has_body_write() {
            let over = if agent.is_some() {
                OverEditors::Refuse
            } else {
                OverEditors::Replace
            };
            let owned_agent = agent.map(|by| {
                (
                    by.token_id.to_owned(),
                    by.token_name.to_owned(),
                    by.notify_self,
                )
            });
            let (journal_id, entry_id, patch, modified_by) = (
                journal_id.to_owned(),
                entry_id.to_owned(),
                patch.clone(),
                modified_by.to_owned(),
            );
            let cards = vec![(entry_id.clone(), journal_id.clone())];
            self.collab()
                .write_whole_over(self, cards, over, async move |app| {
                    let agent = owned_agent
                        .as_ref()
                        .map(|(token_id, token_name, notify_self)| ByAgent {
                            token_id,
                            token_name,
                            notify_self: *notify_self,
                        });
                    app.store_telling(notification)
                        .patch_journal_entry(&journal_id, &entry_id, &patch, &modified_by, agent)
                        .await
                        .map_err(|error| map_entry_patch_error(error, body_field))
                })
                .await?
        } else {
            let _structure = self.collab().changing_structure(self, journal_id).await;
            self.store_telling(notification)
                .patch_journal_entry(journal_id, entry_id, patch, modified_by, agent)
                .await
                .map_err(|error| map_entry_patch_error(error, body_field))?
        };
        log_notification(notification, ChangeAction::Update, &patched.id);
        self.tell(Changes::in_workspace(&container.workspace_id).changed([patched.clone()]));
        Ok(patched)
    }

    /// Moves a journal entry to the journal's trash, closing any open collaborative room.
    ///
    /// # Errors
    ///
    /// Returns 403 if caller lacks edit rights, 404 if the entry is not on this journal,
    /// or store errors.
    pub async fn delete_journal_entry(
        &self,
        on: &Reached,
        entry: &Block,
        notification: ChangeNotification,
    ) -> Result<(), AppError> {
        let workspace_id = writing_entry(
            on,
            (entry, BlockType::JournalEntry),
            DELETE_JOURNAL_ENTRY_DENIED,
        )?
        .workspace_id
        .clone();
        let entry_id = entry.id.as_str();
        let (journal_id, removed, by) = (
            on.container_id().to_owned(),
            entry_id.to_owned(),
            on.user_id().to_owned(),
        );
        self.collab()
            .remove(self, Deletion::Block(removed.clone()), async move |app| {
                Ok(app
                    .store()
                    .delete_journal_entry(&journal_id, &removed, &by)
                    .await?)
            })
            .await?;
        log_notification(notification, ChangeAction::Delete, entry_id);
        self.tell(Changes::in_workspace(&workspace_id).deleted([entry.clone()]));
        Ok(())
    }

    /// Lists deleted entries in the journal's trash.
    ///
    /// # Errors
    ///
    /// Returns 403 if caller lacks edit rights or store errors.
    pub async fn deleted_journal_entries(
        &self,
        on: &Reached,
        page: ListPage,
    ) -> Result<Vec<DeletedJournalEntry>, AppError> {
        on.require(ContainerPermission::ManageCards, JOURNAL_TRASH_DENIED)?;
        Ok(self
            .store()
            .get_deleted_journal_entries(on.container_id(), Some(page.paging()))
            .await?)
    }

    /// Restores a deleted entry from the journal's trash.
    ///
    /// # Errors
    ///
    /// Returns 403 if caller lacks edit rights, 404 if not in trash, 400 if full, or
    /// store errors.
    pub async fn undelete_journal_entry(
        &self,
        on: &Reached,
        entry_id: &str,
    ) -> Result<JournalEntry, AppError> {
        let journal = on.require(
            ContainerPermission::ManageCards,
            UNDELETE_JOURNAL_ENTRY_DENIED,
        )?;
        let (journal_id, user_id) = (on.container_id(), on.user_id());
        let restored = {
            let _structure = self.collab().changing_structure(self, journal_id).await;
            self.store()
                .undelete_journal_entry(journal_id, entry_id, ENTRIES_PER_JOURNAL, user_id)
                .await
        };
        let entry = restored.or_missing("entry")?;
        log_notification(ChangeNotification::Send, ChangeAction::Add, entry_id);
        self.tell(Changes::in_workspace(&journal.workspace_id).changed([entry.clone()]));
        Ok(JournalEntry::from(entry))
    }

    /// Renders `entry.body` as Markdown (`bodyMarkdown`, `hasComplexBlocks`) for `reader`.
    ///
    /// # Errors
    ///
    /// Returns store errors if user/file names cannot be resolved.
    pub async fn put_journal_entry_in_markdown(
        &self,
        reader: MarkdownReader<'_>,
        entry: &mut JournalEntry,
    ) -> Result<(), AppError> {
        entry.body = None;
        self.collab()
            .write_bodies(self, std::slice::from_ref(&entry.id))
            .await?;
        let current = self.block(&entry.id).await?;
        entry.updated_at = current.updated_at;
        entry.modified_by = current.modified_by;
        let rendered = self
            .body_in_markdown(reader, &entry.journal_id, current.body.as_ref())
            .await?;
        entry.body_markdown = Some(rendered.markdown);
        entry.has_complex_blocks = Some(!rendered.complex_blocks.is_empty());
        Ok(())
    }
}

/// Maps `BodyFileNotOfContainer` to `body_field` (`"body"` or `"appendBody"`), for a
/// journal's entry and a diary's alike.
pub(super) fn map_entry_patch_error(
    error: fvoci_store::StoreError,
    body_field: &'static str,
) -> AppError {
    if matches!(
        &error,
        fvoci_store::StoreError::InvalidBlock {
            source: fvoci_model::BlockError::BodyFileNotOfContainer,
            ..
        }
    ) {
        return AppError::bad_request(fvoci_model::BlockError::BodyFileNotOfContainer)
            .with_field(body_field);
    }
    AppError::from(error)
}
