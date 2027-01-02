//! The workspaces of an organization, as its administrators make, rename, trash and
//! restore them, and step into one and out of it.

use fvoci_model::{Named, OrgWorkspace, Workspace, is_id, new_id, required_name};
use fvoci_store::{Joining, StoreError, Taken, WorkspaceTrashing};

use crate::app::App;
use crate::collab::AccessScope;
use crate::error::{AppError, OrMissing, Reason};

/// The name of a workspace as it is stored: trimmed, non-empty, within the name length
/// ceiling, and free of control, invisible, and bidirectional override characters.
fn workspace_name(name: &str) -> Result<String, AppError> {
    required_name(name, Named::Workspace).map_err(AppError::from)
}

fn name_taken() -> AppError {
    AppError::conflict("another workspace of the organization has the name")
        .with_reason(Reason::WorkspaceNameTaken)
        .with_field("name")
}

fn workspace_not_found() -> AppError {
    AppError::not_found("workspace")
}

/// A workspace named by text that is no identifier is not there, as one nobody has.
fn known_workspace(workspace_id: &str) -> Result<(), AppError> {
    if is_id(workspace_id) {
        Ok(())
    } else {
        Err(workspace_not_found())
    }
}

impl App {
    /// Every workspace of the organization, in use and in the trash, with what the
    /// administrator `viewer_id` is in each. Nothing of what is in them.
    ///
    /// # Errors
    ///
    /// Returns the store's error if they cannot be read.
    pub async fn org_workspaces(&self, viewer_id: &str) -> Result<Vec<OrgWorkspace>, AppError> {
        Ok(self.store().org_workspaces(viewer_id).await?)
    }

    /// The workspace of the organization as its administrators list it.
    async fn org_workspace(
        &self,
        viewer_id: &str,
        workspace_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        self.org_workspaces(viewer_id)
            .await?
            .into_iter()
            .find(|workspace| workspace.id == workspace_id)
            .ok_or_else(workspace_not_found)
    }

    /// Makes a workspace of the organization, on behalf of `actor_id`. Nobody is a
    /// member of it, its maker neither: an administrator of the organization joins it
    /// to work in it.
    ///
    /// # Errors
    ///
    /// Returns a 400 for a name that is no name, a 409 with the reason
    /// `workspace_name_taken` if another workspace in use has it, and the store's error.
    pub async fn create_org_workspace(
        &self,
        name: &str,
        actor_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        let workspace = Workspace {
            id: new_id(),
            title: workspace_name(name)?,
            modified_by: actor_id.to_owned(),
            ..Workspace::default()
        };
        match self
            .store()
            .create_named_workspace(&workspace, actor_id)
            .await
        {
            Ok(()) => self.org_workspace(actor_id, &workspace.id).await,
            Err(StoreError::Conflict(Taken::WorkspaceName)) => Err(name_taken()),
            Err(error) => Err(error.into()),
        }
    }

    /// Renames a workspace of the organization that is in use, on behalf of `actor_id`.
    ///
    /// # Errors
    ///
    /// As [`App::create_org_workspace`], and a 404 if there is no such workspace in use.
    pub async fn rename_org_workspace(
        &self,
        workspace_id: &str,
        name: &str,
        actor_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        known_workspace(workspace_id)?;
        let name = workspace_name(name)?;
        match self
            .store()
            .rename_workspace(workspace_id, &name, actor_id)
            .await
        {
            Ok(()) => self.org_workspace(actor_id, workspace_id).await,
            Err(StoreError::Conflict(Taken::WorkspaceName)) => Err(name_taken()),
            Err(error) if error.is_not_found() => Err(workspace_not_found()),
            Err(error) => Err(error.into()),
        }
    }

    /// Puts a workspace of the organization in the trash, on behalf of `actor_id`: it is
    /// there for nobody, its links open nothing, and it goes for good when it has been
    /// in the trash as long as a board is kept there.
    ///
    /// # Errors
    ///
    /// Returns a 404 if there is no such workspace in use, a 409 with the reason
    /// `default_workspace` for the organization's default workspace, and the store's
    /// error.
    pub async fn trash_org_workspace(
        &self,
        workspace_id: &str,
        actor_id: &str,
    ) -> Result<(), AppError> {
        known_workspace(workspace_id)?;
        self.collab()
            .narrowing_access(self, &AccessScope::workspace(workspace_id));
        match self
            .store()
            .trash_workspace(workspace_id, actor_id)
            .await
            .or_missing("organization")?
        {
            WorkspaceTrashing::Done => {
                self.ws().stop_following_workspace(workspace_id);
                // The rooms ask again even if its links cannot be read now.
                let readers = self.end_shared_readers(Some(workspace_id)).await;
                self.collab()
                    .recheck_access(self, AccessScope::workspace(workspace_id))
                    .await;
                readers?;
                Ok(())
            }
            WorkspaceTrashing::NotFound => Err(workspace_not_found()),
            WorkspaceTrashing::Default => Err(AppError::conflict(
                "the organization's default workspace cannot be deleted",
            )
            .with_reason(Reason::DefaultWorkspace)),
        }
    }

    /// Brings a workspace of the organization back from the trash as it was, on behalf
    /// of `actor_id`.
    ///
    /// # Errors
    ///
    /// Returns a 404 if no such workspace is in the trash, a 409 with the reason
    /// `workspace_name_taken` if a workspace in use took its name meanwhile, and the
    /// store's error.
    pub async fn restore_org_workspace(
        &self,
        workspace_id: &str,
        actor_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        known_workspace(workspace_id)?;
        match self.store().restore_workspace(workspace_id, actor_id).await {
            Ok(()) => self.org_workspace(actor_id, workspace_id).await,
            Err(StoreError::Conflict(Taken::WorkspaceName)) => Err(name_taken()),
            Err(error) if error.is_not_found() => Err(workspace_not_found()),
            Err(error) => Err(error.into()),
        }
    }

    /// Makes the administrator `user_id` of the organization an administrator of one of
    /// its workspaces in use, as the organization's, which the workspace's members see
    /// recorded. Nothing changes for one who is its administrator already.
    ///
    /// # Errors
    ///
    /// Returns a 404 if there is no such workspace in use, or the user administers the
    /// organization no more, and the store's error.
    pub async fn join_org_workspace(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        known_workspace(workspace_id)?;
        match self
            .store()
            .join_workspace_as_org_admin(workspace_id, user_id)
            .await?
        {
            Joining::Joined => {
                self.ws().workspace_role_changed(workspace_id, user_id);
                self.collab()
                    .recheck_access(self, AccessScope::workspace(workspace_id).of_user(user_id))
                    .await;
                self.org_workspace(user_id, workspace_id).await
            }
            Joining::Already => {
                self.collab()
                    .recheck_access(self, AccessScope::workspace(workspace_id).of_user(user_id))
                    .await;
                self.org_workspace(user_id, workspace_id).await
            }
            Joining::NotFound => Err(workspace_not_found()),
            Joining::NoOrgAdmin => Err(AppError::not_found("organization")),
        }
    }

    /// Takes the administrator `user_id` of the organization out of a workspace they
    /// joined as one: they are what they were in it before, or no member, which the
    /// workspace's members see recorded. Nothing changes for one who did not join it so.
    ///
    /// # Errors
    ///
    /// Returns a 404 if the organization has no such workspace, and the store's error.
    pub async fn leave_org_workspace(
        &self,
        workspace_id: &str,
        user_id: &str,
    ) -> Result<OrgWorkspace, AppError> {
        known_workspace(workspace_id)?;
        self.collab()
            .narrowing_access(self, &AccessScope::workspace(workspace_id).of_user(user_id));
        if self
            .store()
            .leave_workspace_as_org_admin(workspace_id, user_id)
            .await?
        {
            self.ws().follow_only_own_workspaces(user_id).await;
            self.collab()
                .recheck_access(self, AccessScope::workspace(workspace_id).of_user(user_id))
                .await;
        }
        self.org_workspace(user_id, workspace_id).await
    }
}
