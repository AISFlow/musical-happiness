//! `MKCOL` for `/dav/vault/**`: a new Wiki, a folder of a Wiki page or a Course chapter.

use fvoci_model::{Container, ContainerKind, ContainerVisibility, NewPage, NewUnit, UnitKind};

use super::VaultWorkspace;
use super::tree::{ContainerTree, VaultContainerEntry, is_same_folded_name};
use crate::app::body_markdown::ATTACHMENTS_FOLDER;
use crate::app::export_markdown::names::name_of;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Outcome of creating a subcollection via `MKCOL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MkcolError {
    /// Target already exists (`405 Method Not Allowed`).
    AlreadyExists,
    /// Missing parent collection (`409 Conflict`).
    MissingParent,
    /// Container kind or target path forbids creating collections (`403 Forbidden`).
    Forbidden,
    /// Empty-Wiki-folder marker capacity exhausted (`507 Insufficient Storage`).
    StorageFull,
    /// Underlying application error.
    App,
}

impl VaultWorkspace {
    /// Creates a new `Wiki` container at the vault root (`MKCOL /<Title>`).
    ///
    /// # Errors
    ///
    /// Returns `400` if empty or if sanitized projection differs from `folder_name`, `403`
    /// on read-only tokens, `409` on name conflict (mapped to `405` by caller), or store errors.
    pub(crate) async fn mkcol_container(
        &self,
        folder_name: &str,
    ) -> Result<VaultContainerEntry, AppError> {
        self.require_write()?;
        let title = folder_name.trim();
        if title.is_empty() {
            return Err(AppError::bad_request("container title cannot be empty"));
        }
        let projected = name_of(title, "wiki");
        if projected != folder_name {
            return Err(AppError::bad_request(
                "container folder name contains characters that cannot be preserved verbatim",
            ));
        }
        let existing = self.list_containers().await?;
        if existing
            .iter()
            .any(|e| is_same_folded_name(&e.folder_name, folder_name))
        {
            return Err(AppError::conflict("container folder already exists"));
        }
        let container = Container {
            workspace_id: self.workspace_id.clone(),
            kind: ContainerKind::Wiki,
            title: title.to_owned(),
            visibility: ContainerVisibility::Private,
            ..Container::default()
        };
        let created = self
            .app
            .create_container_with_admin(container, &self.user_id)
            .await?;
        Ok(VaultContainerEntry {
            container: created,
            folder_name: projected,
        })
    }

    /// Creates a subfolder inside `tree` (`MKCOL`):
    /// - `Wiki`: exposes or creates a page directory under an existing parent.
    /// - `Course`: creates a top-level chapter (depth 1 only).
    /// - `Trip` / `Journal` / `Board`: refused (`Forbidden`).
    ///
    /// # Errors
    ///
    /// Returns `(MkcolError, Option<AppError>)` so the HTTP handler maps RFC 4918 statuses.
    pub(crate) async fn mkcol_in_container(
        &self,
        tree: &ContainerTree,
        rel_segments: &[String],
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        if !self.can_write {
            return Err((MkcolError::Forbidden, None));
        }
        let Some((leaf, parent_rel)) = rel_segments.split_last() else {
            return Err((MkcolError::AlreadyExists, None));
        };
        if is_same_folded_name(leaf, ATTACHMENTS_FOLDER)
            || parent_rel
                .first()
                .is_some_and(|s| is_same_folded_name(s, ATTACHMENTS_FOLDER))
        {
            return Err((MkcolError::AlreadyExists, None));
        }
        if tree.is_name_taken(parent_rel, leaf, &[]) || self.find_note(tree, rel_segments).is_some()
        {
            return Err((MkcolError::AlreadyExists, None));
        }
        let on = self
            .app
            .reach(&self.user_id, &tree.container.id)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        if on
            .require(ContainerPermission::ManageCards, "access denied")
            .is_err()
        {
            return Err((MkcolError::Forbidden, None));
        }
        match tree.container.kind {
            ContainerKind::Wiki => self.mkcol_wiki(&on, tree, parent_rel, leaf).await,
            ContainerKind::Course => self.mkcol_course(&on, parent_rel, leaf).await,
            ContainerKind::Trip
            | ContainerKind::Journal
            | ContainerKind::Board
            | ContainerKind::Diary => Err((MkcolError::Forbidden, None)),
        }
    }

    async fn mkcol_wiki(
        &self,
        on: &crate::app::Reached,
        tree: &ContainerTree,
        parent_rel: &[String],
        leaf: &str,
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        let Some(parent_id) = tree.parent_id_for_folder(parent_rel) else {
            return Err((MkcolError::MissingParent, None));
        };
        let note_name = format!("{leaf}.md");
        let sibling_note = [parent_rel, std::slice::from_ref(&note_name)].concat();
        if let Some(existing_page) = self.find_note(tree, &sibling_note) {
            return self
                .runtime()
                .mark_empty_wiki_dir(
                    &self.org_id,
                    &self.workspace_id,
                    &self.user_id,
                    &existing_page.block.id,
                )
                .map_err(|_| (MkcolError::StorageFull, None));
        }
        // The page `guide` cannot have the folder `guide/` beside a page `Guide`.
        if tree.is_name_taken(parent_rel, &note_name, &[]) {
            return Err((MkcolError::AlreadyExists, None));
        }
        if !self.runtime().has_empty_wiki_dir_room(
            &self.org_id,
            &self.workspace_id,
            &self.user_id,
            "",
        ) {
            return Err((MkcolError::StorageFull, None));
        }
        let new_page = NewPage {
            title: leaf.to_owned(),
            icon: String::new(),
            parent_id,
            after: None,
        };
        let created = self
            .app
            .create_page(on, &new_page)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        if self
            .runtime()
            .mark_empty_wiki_dir(&self.org_id, &self.workspace_id, &self.user_id, &created.id)
            .is_err()
        {
            if let Ok(block) = self.app.page_of(&tree.container.id, &created.id).await
                && let Err(err) = self.app.delete_page(on, &block).await
            {
                tracing::warn!(
                    page_id = %created.id,
                    error = %err,
                    "failed to roll back newly created MKCOL wiki page after marker cap hit"
                );
            }
            return Err((MkcolError::StorageFull, None));
        }
        Ok(())
    }

    async fn mkcol_course(
        &self,
        on: &crate::app::Reached,
        parent_rel: &[String],
        leaf: &str,
    ) -> Result<(), (MkcolError, Option<AppError>)> {
        if !parent_rel.is_empty() {
            return Err((MkcolError::Forbidden, None));
        }
        let new_chapter = NewUnit {
            kind: UnitKind::Chapter,
            title: leaf.to_owned(),
            ..NewUnit::default()
        };
        self.app
            .create_unit(on, &new_chapter)
            .await
            .map_err(|e| (MkcolError::App, Some(e)))?;
        Ok(())
    }
}
