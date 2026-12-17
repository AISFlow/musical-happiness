//! `DELETE`, `MOVE`, and `COPY` mutations for `/dav/vault/**`.
//!
//! All user-content deletions move items to **FVOCI** Trash (never hard-deleting notes or
//! containers); unreferenced attachments are released while referenced attachments
//! (live, trash, version history, or revision seals) return `409 Conflict`.

use std::collections::HashMap;

use fvoci_model::{ContainerKind, ContainerPatch, PageMove, PagePatch, UnitMove, UnitPatch};
use fvoci_store::DeleteFileOutcome;
use fvoci_webdav::Overwrite;

use super::VaultWorkspace;
use super::parse::title_from_filename;
use super::tree::{
    ContainerTree, VaultAttachmentEntry, VaultContainerEntry, VaultFolderEntry, VaultFolderKind,
    VaultNoteEntry,
};
use super::write_items::{rename_note_title, trash_note};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl VaultWorkspace {
    /// Deletes an attachment if and only if zero `file_refs` and zero revision seals
    /// reference it (`409` if referenced, `204` once deleted).
    ///
    /// # Errors
    ///
    /// Returns `403`, `404`, `409 Conflict` when referenced, or store errors.
    pub(crate) async fn delete_attachment(
        &self,
        tree: &ContainerTree,
        entry: &VaultAttachmentEntry,
    ) -> Result<(), AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to delete attachment",
        )?;
        self.app.write_container_bodies(&tree.container.id).await?;
        match self
            .app
            .store()
            .delete_unreferenced_file(&tree.container.id, &entry.record.stored_name)
            .await?
        {
            DeleteFileOutcome::NotFound => Err(AppError::not_found("file")),
            DeleteFileOutcome::Referenced => Err(AppError::conflict(
                "attachment is still referenced by a block, trash item, version history, or revision seal",
            )),
            DeleteFileOutcome::Deleted {
                file,
                zeroed_blob_paths,
            } => {
                self.app.remove_files(&[*file]).await;
                self.app.remove_zeroed_blobs(&zeroed_blob_paths).await;
                Ok(())
            }
        }
    }

    /// Soft-deletes a `.md` note into **FVOCI** Trash.
    ///
    /// # Errors
    ///
    /// Returns `403`, `404`, or store errors.
    pub(crate) async fn delete_note(
        &self,
        tree: &ContainerTree,
        note: &VaultNoteEntry,
    ) -> Result<(), AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        trash_note(self, &on, tree, note).await?;
        self.clear_runtime_markers_for_block(&tree.container.id, &note.block.id);
        Ok(())
    }

    /// Soft-deletes a container subfolder into **FVOCI** Trash (refusing `attachments/`).
    ///
    /// # Errors
    ///
    /// Returns `403` for `attachments/` or unpermitted users, or store errors.
    pub(crate) async fn delete_folder(
        &self,
        tree: &ContainerTree,
        folder: &VaultFolderEntry,
    ) -> Result<(), AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to delete folder",
        )?;
        match &folder.kind {
            VaultFolderKind::Attachments => Err(AppError::forbidden(
                "cannot delete built-in attachments folder",
            )),
            VaultFolderKind::WikiPageFolder { page_id } => {
                let (_, direct_notes) = tree.direct_children(&folder.rel_path);
                for child in direct_notes {
                    self.delete_note(tree, child).await?;
                }
                self.clear_subtree_markers(tree, &folder.rel_path);
                self.runtime()
                    .clear_empty_wiki_dir(&self.org_id, &self.workspace_id, page_id);
                Ok(())
            }
            VaultFolderKind::CourseChapter { chapter_id } => {
                let block = self.app.unit_of(&tree.container.id, chapter_id).await?;
                self.app.delete_unit(&on, &block).await?;
                self.clear_subtree_markers(tree, &folder.rel_path);
                Ok(())
            }
        }
    }

    /// Soft-deletes a container into **FVOCI** Trash.
    ///
    /// # Errors
    ///
    /// Returns `403` without `ContainerPermission::Delete` or store errors.
    pub(crate) async fn delete_container(
        &self,
        entry: &VaultContainerEntry,
    ) -> Result<(), AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &entry.container.id).await?;
        on.require(
            ContainerPermission::Delete,
            "access denied to delete container",
        )?;
        self.app
            .delete_container(&entry.container.id, &self.user_id)
            .await
    }

    /// Renames a container at the vault root (`MOVE /Old` -> `/New`).
    ///
    /// # Errors
    ///
    /// Returns `403`, `409` on title conflict, or store errors.
    pub(crate) async fn rename_container(
        &self,
        entry: &VaultContainerEntry,
        new_title: &str,
    ) -> Result<(), AppError> {
        self.require_write()?;
        let on = self.app.reach(&self.user_id, &entry.container.id).await?;
        on.require(
            ContainerPermission::ManageProperties,
            "access denied to rename container",
        )?;
        let patch = ContainerPatch {
            title: Some(new_title.to_owned()),
            ..ContainerPatch::default()
        };
        self.app
            .patch_container(&patch, &entry.container.id, &self.user_id)
            .await?;
        Ok(())
    }

    /// Renames and/or reparents a `.md` note within `tree`. Returns `true` if destination
    /// was newly created (`201`), `false` if an existing destination was overwritten (`204`).
    ///
    /// # Errors
    ///
    /// Returns `403`, `405` if destination is a folder, `409` on missing destination parent,
    /// `412` when destination exists and `overwrite == false`, or store errors.
    pub(crate) async fn move_note(
        &self,
        tree: &ContainerTree,
        src: &VaultNoteEntry,
        dst_rel: &[String],
        overwrite: Overwrite,
    ) -> Result<bool, AppError> {
        self.require_write()?;
        if tree.find_folder(dst_rel).is_some() {
            return Err(AppError::method_not_allowed());
        }
        let (dst_file, dst_parent_rel) = dst_rel
            .split_last()
            .ok_or_else(|| AppError::bad_request("missing destination filename"))?;
        let dst_parent_id = tree
            .parent_id_for_folder(dst_parent_rel)
            .ok_or_else(|| AppError::conflict("destination parent does not exist"))?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to move note",
        )?;
        let existing_dst = tree
            .find_note(dst_rel, self.runtime(), &self.org_id, &self.workspace_id)
            .filter(|n| n.block.id != src.block.id);
        if existing_dst.is_some() && overwrite != Overwrite::Allowed {
            return Err(AppError::precondition_failed("destination already exists"));
        }
        // Perform reparent (including Wiki cycle/depth validation) and rename BEFORE
        // trashing `existing_dst` so a rejected move never leaves `existing_dst` trashed.
        if dst_parent_id != src.block.parent_id {
            if tree.container.kind == ContainerKind::Wiki
                && is_wiki_self_or_ancestor(tree, &src.block.id, &dst_parent_id)
            {
                return Err(AppError::bad_request(
                    "cannot move a wiki page under itself or a descendant",
                ));
            }
            self.reparent_note(&on, tree, src, dst_parent_id).await?;
        }
        let new_title =
            title_from_filename(tree.container.kind, dst_file, src.block.shown_number());
        if !new_title.is_empty() && new_title != src.block.title {
            rename_note_title(self, &on, tree, src, new_title).await?;
        }
        let overwritten = if let Some(dst) = existing_dst {
            trash_note(self, &on, tree, dst).await?;
            self.clear_runtime_markers_for_block(&tree.container.id, &dst.block.id);
            true
        } else {
            false
        };
        self.runtime().clear_put_aliases_for_block(
            &self.org_id,
            &self.workspace_id,
            &tree.container.id,
            &src.block.id,
        );
        Ok(!overwritten)
    }

    async fn reparent_note(
        &self,
        on: &crate::app::Reached,
        tree: &ContainerTree,
        src: &VaultNoteEntry,
        dst_parent_id: String,
    ) -> Result<(), AppError> {
        match tree.container.kind {
            ContainerKind::Wiki => {
                let block = self.app.page_of(&tree.container.id, &src.block.id).await?;
                let to = PageMove {
                    parent_id: dst_parent_id,
                    after: None,
                };
                self.app.move_page(on, &block, &to).await?;
                Ok(())
            }
            ContainerKind::Course => {
                let block = self
                    .app
                    .content_unit_of(&tree.container.id, &src.block.id)
                    .await?;
                let to = UnitMove {
                    parent_id: dst_parent_id,
                    after: None,
                };
                self.app.move_unit(on, &block, &to).await?;
                Ok(())
            }
            _ => Err(AppError::forbidden(
                "cannot reparent notes in this container",
            )),
        }
    }

    /// Renames/reparents a Wiki page folder or Course chapter.
    ///
    /// # Errors
    ///
    /// Returns `403`, `409`, or store errors.
    pub(crate) async fn move_folder(
        &self,
        tree: &ContainerTree,
        src: &VaultFolderEntry,
        dst_rel: &[String],
    ) -> Result<(), AppError> {
        self.require_write()?;
        let (dst_leaf, dst_parent_rel) = dst_rel
            .split_last()
            .ok_or_else(|| AppError::bad_request("missing destination folder name"))?;
        let on = self.app.reach(&self.user_id, &tree.container.id).await?;
        on.require(
            ContainerPermission::ManageCards,
            "access denied to move folder",
        )?;
        match &src.kind {
            VaultFolderKind::Attachments => Err(AppError::forbidden(
                "cannot move built-in attachments folder",
            )),
            VaultFolderKind::WikiPageFolder { page_id } => {
                let Some(dst_parent_id) = tree.parent_id_for_folder(dst_parent_rel) else {
                    return Err(AppError::conflict("destination parent does not exist"));
                };
                let block = self.app.page_of(&tree.container.id, page_id).await?;
                if dst_parent_id != block.parent_id {
                    let to = PageMove {
                        parent_id: dst_parent_id,
                        after: None,
                    };
                    self.app.move_page(&on, &block, &to).await?;
                }
                if dst_leaf != &block.title {
                    let fresh = self.app.page_of(&tree.container.id, page_id).await?;
                    let patch = PagePatch {
                        title: Some(dst_leaf.clone()),
                        ..PagePatch::default()
                    };
                    self.app.patch_page(&on, &fresh, patch, None).await?;
                }
                Ok(())
            }
            VaultFolderKind::CourseChapter { chapter_id } => {
                if !dst_parent_rel.is_empty() {
                    return Err(AppError::forbidden("course chapters cannot be nested"));
                }
                let block = self.app.unit_of(&tree.container.id, chapter_id).await?;
                let patch = UnitPatch {
                    title: Some(dst_leaf.clone()),
                    ..UnitPatch::default()
                };
                self.app.patch_unit(&on, &block, patch, None).await?;
                Ok(())
            }
        }
    }

    fn clear_runtime_markers_for_block(&self, container_id: &str, block_id: &str) {
        self.runtime().clear_put_aliases_for_block(
            &self.org_id,
            &self.workspace_id,
            container_id,
            block_id,
        );
        self.runtime()
            .clear_empty_wiki_dir(&self.org_id, &self.workspace_id, block_id);
    }

    fn clear_subtree_markers(&self, tree: &ContainerTree, folder_rel: &[String]) {
        for note in &tree.notes {
            if note.rel_path.len() > folder_rel.len()
                && note.rel_path[..folder_rel.len()] == *folder_rel
            {
                self.clear_runtime_markers_for_block(&tree.container.id, &note.block.id);
            }
        }
        for sub in &tree.folders {
            if sub.rel_path.len() > folder_rel.len()
                && sub.rel_path[..folder_rel.len()] == *folder_rel
                && let VaultFolderKind::WikiPageFolder { page_id } = &sub.kind
            {
                self.runtime()
                    .clear_empty_wiki_dir(&self.org_id, &self.workspace_id, page_id);
            }
        }
    }
}

fn is_wiki_self_or_ancestor(tree: &ContainerTree, src_id: &str, dst_parent_id: &str) -> bool {
    if dst_parent_id.is_empty() {
        return false;
    }
    let parents: HashMap<&str, &str> = tree
        .notes
        .iter()
        .map(|n| (n.block.id.as_str(), n.block.parent_id.as_str()))
        .collect();
    let mut cursor = dst_parent_id;
    for _ in 0..=parents.len() {
        if cursor == src_id {
            return true;
        }
        let Some(&next) = parents.get(cursor) else {
            return false;
        };
        if next.is_empty() {
            return false;
        }
        cursor = next;
    }
    false
}
