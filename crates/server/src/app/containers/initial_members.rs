//! Application-layer orchestration for atomically creating a board or wiki together with
//! initial direct user and team grants.

use fvoci_model::{
    Block, CategoryType, CheckedInitialMembers, Container, ContainersAndBlocks, new_id,
};
use fvoci_store::InitialMembersError;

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

        let members = {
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
        // `announce_created` already sends `containerChanged`, optional `blockChanged`, and
        // bounded direct `containerMemberChanged` events to every effective reader (including
        // members of initially granted teams), so no per-team-user fan-out is needed here.
        self.announce_created(&created, &members).await;

        if !container.is_template {
            let other_members: Vec<String> = members
                .into_iter()
                .filter(|member| member.user_id != user_id)
                .map(|member| member.user_id)
                .collect();
            self.file_initial_members_post_commit(
                &container.id,
                &container.workspace_id,
                user_id,
                other_members,
            )
            .await;
        }
        Ok(container)
    }

    /// Files the creator's sidebar synchronously (matching `create_container_with_admin`),
    /// and runs other initial members' batched notifications plus sidebar filing in the
    /// background so creating with up to 200 members stays O(1) DB round trips on `201`.
    async fn file_initial_members_post_commit(
        &self,
        container_id: &str,
        workspace_id: &str,
        user_id: &str,
        other_members: Vec<String>,
    ) {
        if let Err(error) = self
            .add_containers_to_default_category(user_id, workspace_id, &[container_id.to_owned()])
            .await
        {
            tracing::warn!(
                container_id,
                user_id,
                %error,
                "failed to file newly created container into creator default category"
            );
        }
        if other_members.is_empty() {
            return;
        }
        let app = self.clone();
        let container_id = container_id.to_owned();
        let workspace_id = workspace_id.to_owned();
        let actor_id = user_id.to_owned();
        self.spawn_background(async move {
            if let Err(error) = app
                .store()
                .note_added_to_container_batch(&container_id, &other_members, &actor_id)
                .await
            {
                tracing::warn!(
                    %container_id,
                    recipients = other_members.len(),
                    %error,
                    "failed to note added_to_container notifications"
                );
            }
            for member_id in &other_members {
                if let Err(error) = app
                    .file_initial_member_in_default_category(
                        member_id,
                        &workspace_id,
                        &container_id,
                    )
                    .await
                {
                    tracing::warn!(
                        %container_id,
                        user_id = %member_id,
                        %error,
                        "failed to file newly created container into member default category"
                    );
                }
            }
        });
    }

    /// Files `container_id` into `member_id`'s default category only if they are still a
    /// member and have not already filed it elsewhere, broadcasting on insert.
    async fn file_initial_member_in_default_category(
        &self,
        member_id: &str,
        workspace_id: &str,
        container_id: &str,
    ) -> Result<(), AppError> {
        let categories = self
            .user_category_containers(member_id, workspace_id)
            .await?;
        let Some(default_category_id) = categories
            .iter()
            .find(|entry| entry.category.category_type == CategoryType::System)
            .map(|entry| entry.category.id.clone())
        else {
            return Ok(());
        };
        let inserted = self
            .store()
            .file_container_in_default_category_if_member(
                member_id,
                workspace_id,
                container_id,
                &default_category_id,
            )
            .await?;
        if inserted {
            let updated = self
                .read_category_containers(member_id, workspace_id)
                .await?;
            self.tell_category_containers(workspace_id, member_id, &default_category_id, &updated)
                .await?;
        }
        Ok(())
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
