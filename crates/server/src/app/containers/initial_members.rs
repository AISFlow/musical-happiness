//! Application-layer orchestration for atomically creating a board or wiki together with
//! initial direct user and team grants.

use fvoci_model::{Block, CheckedInitialMembers, Container, ContainersAndBlocks, new_id};
use fvoci_store::{AddedToContainerNotice, CreatedWithMembers, InitialMembersError};

use super::App;
use crate::error::{AppError, Reason};

impl App {
    /// Creates `container` (and optional `first_view`), makes `user_id` its admin, and
    /// writes every initial direct user and team grant from `initial` in one database
    /// transaction.
    ///
    /// When `first_view` is `None`, `container.id` must be empty (assigned here); when
    /// `first_view` is `Some`, the caller has already checked `refuse_named_id` and
    /// generated `container.id` so the view references it.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `/members/...` when an initial user or team does not belong to
    /// the workspace, 403 (`guest_role_limit`) when a workspace guest is given `admin`,
    /// 400 naming `/id` if `container` carries a caller-supplied ID, or store errors.
    pub async fn create_container_with_initial_members(
        &self,
        mut container: Container,
        mut first_view: Option<Block>,
        user_id: &str,
        initial: &CheckedInitialMembers,
    ) -> Result<Container, AppError> {
        if first_view.is_none() {
            refuse_named_id(&container)?;
            container.id = new_id();
        }
        self.require_makes(&container)?;

        let CreatedWithMembers {
            members,
            team_member_ids,
        } = {
            let _structure = self.collab().changing_structure(self, &container.id).await;
            self.store()
                .create_container_with_initial_members(
                    &mut container,
                    first_view.as_mut(),
                    user_id,
                    initial,
                )
                .await
                .map_err(map_initial_members_error)?
        };

        let created = ContainersAndBlocks {
            containers: vec![container.clone()],
            blocks: first_view.into_iter().collect(),
        };
        self.recheck_made(&created.containers).await;
        self.announce_created(&created, &members).await;

        if !team_member_ids.is_empty() {
            let app = self.clone();
            let workspace_id = container.workspace_id.clone();
            let container_id = container.id.clone();
            self.spawn_background(async move {
                for uid in team_member_ids {
                    app.ws()
                        .broadcast_member_delete(&workspace_id, &container_id, &uid)
                        .await;
                }
            });
        }

        if !container.is_template {
            for member in &members {
                if member.user_id != user_id
                    && let Err(error) = self
                        .store()
                        .note_added_to_container(AddedToContainerNotice {
                            container_id: &container.id,
                            recipient_id: &member.user_id,
                            actor_id: user_id,
                        })
                        .await
                {
                    tracing::warn!(
                        container_id = %container.id,
                        recipient_id = %member.user_id,
                        %error,
                        "failed to note added_to_container notification"
                    );
                }
                // The container and memberships are already committed: log any sidebar
                // filing failure and continue so the caller never receives a 5xx that
                // would trigger duplicate creation retries.
                if let Err(error) = self
                    .add_containers_to_default_category(
                        &member.user_id,
                        &container.workspace_id,
                        std::slice::from_ref(&container.id),
                    )
                    .await
                {
                    tracing::warn!(
                        container_id = %container.id,
                        user_id = %member.user_id,
                        %error,
                        "failed to file newly created container into member default category"
                    );
                }
            }
        }
        Ok(container)
    }
}

fn map_initial_members_error(error: InitialMembersError) -> AppError {
    match error {
        InitialMembersError::GuestRoleLimit { index } => {
            AppError::forbidden("a guest of the workspace is given no role above editor")
                .with_reason(Reason::GuestRoleLimit)
                .with_pointer(format!("/members/users/{index}/role"))
        }
        InitialMembersError::Store(error) => AppError::from(error),
    }
}

/// Refuses a new board that names its own identifier: the server gives it one, however
/// the board is made.
pub(in crate::app) fn refuse_named_id(container: &Container) -> Result<(), AppError> {
    if container.id.is_empty() {
        Ok(())
    } else {
        Err(AppError::bad_request("new board cannot have an ID").with_field("id"))
    }
}
