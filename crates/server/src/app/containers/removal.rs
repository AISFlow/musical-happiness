//! A container put in the trash, read there, and brought back.

use fvoci_model::Container;
use fvoci_store::DeletedContainer;

use super::super::{App, Former};
use crate::collab::{AccessScope, Deletion};
use crate::error::{AppError, OrMissing};
use crate::permissions::ContainerScope;

impl App {
    /// Deletes a board with its blocks and tells the board's members. Deleting a board
    /// that does not exist succeeds.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the board cannot be read or deleted.
    pub async fn delete_container(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        let Some(container) = self.store().get_container(container_id).await.found()? else {
            return Ok(());
        };
        // The memberships go with the board; who is told is who was a member.
        let members = self
            .store()
            .effective_container_members(container_id)
            .await?;
        let (removed, by) = (container_id.to_owned(), user_id.to_owned());
        self.collab()
            .remove(
                self,
                Deletion::Containers(vec![removed.clone()]),
                async move |app| Ok(app.store().delete_container(&removed, &by).await?),
            )
            .await?;
        self.collab()
            .recheck_access(self, AccessScope::container(container_id))
            .await;

        let former = Former {
            members: &members,
            scope: ContainerScope::of(&container),
        };
        self.ws()
            .broadcast_container_delete(&container.workspace_id, &container.id, former)
            .await;
        // The board's sharing went with it; so does whoever followed it by its link.
        self.ws().end_readers_of_container(&container.id);
        Ok(())
    }

    /// Returns a board that is in the trash with the memberships it had, or `None` if
    /// no board of that identifier is there.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the trash cannot be read.
    pub async fn deleted_container(
        &self,
        container_id: &str,
    ) -> Result<Option<DeletedContainer>, AppError> {
        self.store()
            .get_deleted_container(container_id)
            .await
            .found()
    }

    /// Restores a board from the trash, with its blocks, its file records, the
    /// memberships and places in the sidebar of the users who still exist and the roles
    /// of its surviving teams, rechecks its card rooms, tells the board's members and
    /// each user it is filed for, and returns the board.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the board is not in the trash, and the store's
    /// error if it cannot be restored.
    pub async fn undelete_container(
        &self,
        container_id: &str,
        modified_by: &str,
    ) -> Result<Container, AppError> {
        let restored = {
            let _structure = self.collab().changing_structure(self, container_id).await;
            self.store()
                .undelete_container(container_id, modified_by)
                .await
        };
        let container = restored.or_missing("board")?;
        // Its people and its surviving teams have their roles on it again. Its rooms
        // were emptied when it was deleted: this is for an entry under way, which
        // reads the roles again.
        self.collab()
            .recheck_access(self, AccessScope::container(&container.id))
            .await;

        let app = self.clone();
        let restored = container.clone();
        self.spawn_background(async move {
            app.ws()
                .broadcast_container_change(&restored.workspace_id, &restored)
                .await;
            app.tell_where_restored_container_is(&restored).await;
        });
        Ok(container)
    }
}
