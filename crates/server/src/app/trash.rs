//! What is in the trash: boards, wikis, cards, WebDAV files, restoring them, manually
//! purging individual items, and emptying workspace Trash.

use fvoci_model::{DeletedDavItem, DeletedItem, EmptyTrashResult, WorkspaceRole};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};

use super::App;
use super::list_page::ListPage;
use crate::error::{AppError, Reason};

/// Scope selector for WebDAV Trash endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DavTrashScope {
    /// The workspace's drive, and the administrator's own personal drive of the
    /// organization: in a shared organization too, where nothing else lists it.
    Workspace,
    /// Caller's own personal drive.
    Personal,
}

impl App {
    /// Returns one page of the cards of a board that are in the trash, the last deleted
    /// first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deleted_cards(
        &self,
        container_id: &str,
        page: ListPage,
    ) -> Result<Vec<DeletedItem>, AppError> {
        let paging = Some(page.paging());
        let deleted = self.store().get_deleted_cards(container_id, paging).await?;
        Ok(deleted
            .into_iter()
            .map(|deleted| DeletedItem {
                id: deleted.block.id,
                title: deleted.block.title,
                deleted_at: deleted.deleted_at,
                deleted_by: deleted.deleted_by,
                kind: None,
            })
            .collect())
    }

    /// Returns one page of the boards of a workspace that are in the trash and that the user
    /// was an admin of when they were deleted, or, for an administrator of the workspace
    /// (`role`), every one: whom `restoreContainer` lets bring them back. Of the kinds the
    /// handle reaches ([`App::reaching`]). The last deleted first.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deleted_containers(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
        page: ListPage,
    ) -> Result<Vec<DeletedItem>, AppError> {
        let paging = Some(page.paging());
        let deleted = self
            .store()
            .get_deleted_containers(
                workspace_id,
                (role != WorkspaceRole::Admin).then_some(user_id),
                paging,
                self.kinds(),
            )
            .await?;
        Ok(deleted
            .into_iter()
            .map(|deleted| DeletedItem {
                id: deleted.container.id,
                title: deleted.container.title,
                deleted_at: deleted.deleted_at,
                deleted_by: deleted.deleted_by,
                kind: Some(deleted.container.kind),
            })
            .collect())
    }

    /// Permanently deletes a single trashed container, decrementing blob refcounts and
    /// freeing organization storage usage, then deletes zeroed blobs post-commit.
    ///
    /// # Errors
    ///
    /// Returns `404` if no matching trashed container is accessible, or store errors.
    pub async fn purge_deleted_container(
        &self,
        workspace_id: &str,
        container_id: &str,
        user_id: &str,
        role: WorkspaceRole,
    ) -> Result<(), AppError> {
        let only_admin_of = (role != WorkspaceRole::Admin).then_some(user_id);
        let Some(purged) = self
            .store()
            .purge_deleted_container(workspace_id, container_id, only_admin_of, self.kinds())
            .await?
        else {
            return Err(AppError::not_found("deleted container"));
        };
        self.remove_zeroed_blobs(&purged.zeroed_blob_paths).await;
        Ok(())
    }

    /// Permanently empties workspace Trash (containers, blocks, and for workspace admins
    /// also the trashed WebDAV files of the workspace and of their own personal drive, as
    /// the workspace's Trash lists them), freeing storage quota and deleting zeroed blobs
    /// post-commit.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn empty_workspace_trash(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
    ) -> Result<EmptyTrashResult, AppError> {
        let only_admin_of = (role != WorkspaceRole::Admin).then_some(user_id);
        let dav_target = (role == WorkspaceRole::Admin).then_some(DavTrashTarget::Workspace {
            workspace_id,
            also_personal_of: Some(user_id),
        });
        let done = self
            .store()
            .empty_workspace_trash(workspace_id, only_admin_of, self.kinds(), dav_target)
            .await?;
        self.remove_zeroed_blobs(&done.zeroed_blob_paths).await;
        Ok(EmptyTrashResult {
            purged_containers: done.purged_containers,
            purged_blocks: done.purged_blocks,
            purged_files: done.purged_files,
        })
    }

    /// Lists top-level soft-deleted WebDAV files/folders in the workspace or personal drive.
    ///
    /// # Errors
    ///
    /// Returns `403` when a non-admin requests shared workspace WebDAV trash, or store errors.
    pub(crate) async fn deleted_dav_nodes(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
        scope: DavTrashScope,
        page: ListPage,
    ) -> Result<Vec<DeletedDavItem>, AppError> {
        let target = dav_trash_target(workspace_id, user_id, role, scope)?;
        Ok(self
            .store()
            .list_deleted_dav_nodes(target, Some(page.paging()))
            .await?)
    }

    /// Restores a soft-deleted WebDAV file or folder from Trash.
    ///
    /// # Errors
    ///
    /// Returns `403`, `404`, `409 parent_in_trash`, `409 name_conflict`, or store errors.
    pub(crate) async fn restore_deleted_dav_node(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
        scope: DavTrashScope,
        node_id: &str,
    ) -> Result<(), AppError> {
        let target = dav_trash_target(workspace_id, user_id, role, scope)?;
        match self
            .store()
            .restore_deleted_dav_node(target, node_id)
            .await?
        {
            DavRestoreOutcome::Restored(_) => Ok(()),
            DavRestoreOutcome::NotFound => Err(AppError::not_found("deleted file")),
            DavRestoreOutcome::ParentInTrash => Err(AppError::conflict(
                "restore the parent folder before restoring this item",
            )
            .with_reason(Reason::ParentInTrash)),
            DavRestoreOutcome::NameConflict => Err(AppError::conflict(
                "another file or folder with the same name already exists in the parent folder",
            )
            .with_reason(Reason::NameConflict)),
        }
    }

    /// Permanently deletes a soft-deleted WebDAV file or folder from Trash, decrementing
    /// blob refcounts and deleting zeroed blobs post-commit.
    ///
    /// # Errors
    ///
    /// Returns `403`, `404`, or store errors.
    pub(crate) async fn purge_deleted_dav_node(
        &self,
        workspace_id: &str,
        user_id: &str,
        role: WorkspaceRole,
        scope: DavTrashScope,
        node_id: &str,
    ) -> Result<(), AppError> {
        let target = dav_trash_target(workspace_id, user_id, role, scope)?;
        let Some(outcome) = self.store().purge_deleted_dav_node(target, node_id).await? else {
            return Err(AppError::not_found("deleted file"));
        };
        self.remove_zeroed_blobs(&outcome.zeroed_blob_paths).await;
        Ok(())
    }
}

fn dav_trash_target<'a>(
    workspace_id: &'a str,
    user_id: &'a str,
    role: WorkspaceRole,
    scope: DavTrashScope,
) -> Result<DavTrashTarget<'a>, AppError> {
    if scope == DavTrashScope::Personal {
        return Ok(DavTrashTarget::Personal(user_id));
    }
    if role != WorkspaceRole::Admin {
        return Err(AppError::forbidden(
            "only a workspace administrator may manage workspace file trash",
        ));
    }
    // An administrator's own drive is theirs to see in any organization: in a shared one
    // no other Trash of the web app lists it.
    Ok(DavTrashTarget::Workspace {
        workspace_id,
        also_personal_of: Some(user_id),
    })
}
