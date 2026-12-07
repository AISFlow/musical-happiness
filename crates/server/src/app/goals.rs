//! The goals of a workspace as the server serves them, each request for its caller: a
//! key result is read live only from a container the caller reads, as every route to a
//! board asks ([`App::container_read`]), and shown with the value last synced otherwise.
//!
//! A goal is the workspace's and never leaves it: no broadcast, webhook, search index or
//! AI reads it, so a personal space's goals stay its owner's.

use std::collections::HashMap;

use fvoci_model::goal::{
    CheckinCursor, GoalChange, GoalCheckinPage, GoalDetail, GoalFilter, GoalList, GoalView,
    KeyResultChange, KeyResultView, NewGoal, NewGoalCheckin, NewKeyResult, PostedGoalCheckin,
};
use fvoci_model::{ContainerKind, WorkspaceRole, is_id};
use fvoci_store::goals::{GoalReader, GoalRemoval, GoalRemover, ReadContainer};

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;

impl App {
    /// The goals of `workspace_id` that `filter` asks for, as `user_id` reads them.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub async fn list_goals(
        &self,
        workspace_id: &str,
        user_id: &str,
        filter: &GoalFilter,
    ) -> Result<GoalList, AppError> {
        let reader = self.goal_reader(workspace_id, user_id, None).await?;
        Ok(self
            .store()
            .list_goals(workspace_id, filter, &reader, now_millis())
            .await?)
    }

    /// One goal of `workspace_id` with its alignment and history, as `user_id` reads it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, and the store's error if a query
    /// fails.
    pub async fn goal_detail(
        &self,
        workspace_id: &str,
        user_id: &str,
        goal_id: &str,
    ) -> Result<GoalDetail, AppError> {
        let reader = self.goal_reader(workspace_id, user_id, None).await?;
        Ok(self
            .store()
            .get_goal(workspace_id, goal_id, &reader, now_millis())
            .await?)
    }

    /// Makes the goal `new` in `workspace_id`, by `user_id`, and shows it.
    ///
    /// # Errors
    ///
    /// Returns 400 for an owner who is no member or a parent out of place, and the
    /// store's error if a statement fails.
    pub async fn create_goal(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewGoal,
    ) -> Result<GoalView, AppError> {
        let goal = self.store().create_goal(workspace_id, user_id, new).await?;
        Ok(self
            .goal_detail(workspace_id, user_id, &goal.id)
            .await?
            .view)
    }

    /// Changes the goal `goal_id` of `workspace_id`, by `user_id`, and shows it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 400 for a change refused, and the
    /// store's error if a statement fails.
    pub async fn patch_goal(
        &self,
        workspace_id: &str,
        user_id: &str,
        goal_id: &str,
        change: &GoalChange,
    ) -> Result<GoalView, AppError> {
        self.store()
            .update_goal(workspace_id, goal_id, user_id, change)
            .await?;
        Ok(self.goal_detail(workspace_id, user_id, goal_id).await?.view)
    }

    /// Removes the goal `goal_id` of `workspace_id`, at the word of its owner, its maker
    /// or one who administers the workspace (`by`: the user and their role there).
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 403 for anybody else, and the
    /// store's error if a statement fails.
    pub async fn delete_goal(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: (&str, WorkspaceRole),
    ) -> Result<(), AppError> {
        removed(
            self.store()
                .delete_goal(workspace_id, goal_id, remover(by))
                .await?,
        )
    }

    /// Adds the key result `new` to the goal `goal_id`, as `user_id` writes it: a board
    /// it reads is one they read.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 400 for a board the caller does
    /// not read or a goal at its fill, and the store's error if a statement fails.
    pub async fn create_key_result(
        &self,
        workspace_id: &str,
        user_id: &str,
        goal_id: &str,
        new: &NewKeyResult,
    ) -> Result<KeyResultView, AppError> {
        let named = new.source_container_id.as_deref();
        let writer = self.goal_reader(workspace_id, user_id, named).await?;
        Ok(self
            .store()
            .create_key_result(workspace_id, goal_id, new, &writer)
            .await?)
    }

    /// Changes the key result `key_result_id` of the goal `goal_id`, as `user_id` writes it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the goal has no such key result, 400 for a change refused, and the
    /// store's error if a statement fails.
    pub async fn patch_key_result(
        &self,
        workspace_id: &str,
        user_id: &str,
        (goal_id, key_result_id): (&str, &str),
        change: &KeyResultChange,
    ) -> Result<KeyResultView, AppError> {
        let named = change
            .source_container_id
            .as_ref()
            .and_then(Option::as_deref);
        let writer = self.goal_reader(workspace_id, user_id, named).await?;
        Ok(self
            .store()
            .update_key_result(workspace_id, goal_id, key_result_id, change, &writer)
            .await?)
    }

    /// Removes the key result `key_result_id` of the goal `goal_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the goal has no such key result, and the store's error if a
    /// statement fails.
    pub async fn delete_key_result(
        &self,
        workspace_id: &str,
        goal_id: &str,
        key_result_id: &str,
    ) -> Result<(), AppError> {
        Ok(self
            .store()
            .delete_key_result(workspace_id, goal_id, key_result_id)
            .await?)
    }

    /// Posts the check-in `new` of the goal `goal_id` by `user_id`: the progress it keeps
    /// is the goal's as they read it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 400 for an archived goal, and the
    /// store's error if a statement fails.
    pub async fn post_goal_checkin(
        &self,
        workspace_id: &str,
        user_id: &str,
        goal_id: &str,
        new: &NewGoalCheckin,
    ) -> Result<PostedGoalCheckin, AppError> {
        let author = self.goal_reader(workspace_id, user_id, None).await?;
        Ok(self
            .store()
            .post_goal_checkin(workspace_id, goal_id, new, &author)
            .await?)
    }

    /// A page of the check-ins of the goal `goal_id`, newest first.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, and the store's error if a query
    /// fails.
    pub async fn goal_checkins(
        &self,
        workspace_id: &str,
        goal_id: &str,
        cursor: Option<&CheckinCursor>,
        limit: u32,
    ) -> Result<GoalCheckinPage, AppError> {
        Ok(self
            .store()
            .goal_checkins(workspace_id, goal_id, cursor, limit)
            .await?)
    }

    /// Removes the check-in `checkin_id` of the goal `goal_id`, at the word of its author
    /// or of one who administers the workspace (`by`: the user and their role there).
    ///
    /// # Errors
    ///
    /// Returns 404 if the goal has no such check-in, 403 for anybody else, and the
    /// store's error if a statement fails.
    pub async fn delete_goal_checkin(
        &self,
        workspace_id: &str,
        (goal_id, checkin_id): (&str, &str),
        by: (&str, WorkspaceRole),
    ) -> Result<(), AppError> {
        removed(
            self.store()
                .delete_goal_checkin(workspace_id, goal_id, checkin_id, remover(by))
                .await?,
        )
    }

    /// What `user_id` reads of the containers the key results of `workspace_id` read,
    /// and of `named` too: each asked as a route to it asks. A container the user does
    /// not read, or that is not there, is left out alike.
    async fn goal_reader(
        &self,
        workspace_id: &str,
        user_id: &str,
        named: Option<&str>,
    ) -> Result<GoalReader, AppError> {
        let mut ids = self.store().goal_source_containers(workspace_id).await?;
        ids.extend(named.filter(|id| is_id(id)).map(str::to_owned));
        ids.sort_unstable();
        ids.dedup();
        let mut containers = HashMap::with_capacity(ids.len());
        for id in ids {
            let Some(container) = self.container_read(user_id, &id).await? else {
                continue;
            };
            if container.workspace_id != workspace_id {
                continue;
            }
            let read = ReadContainer {
                is_board: container.kind == ContainerKind::Board && !container.is_template,
                title: container.title,
            };
            containers.insert(container.id, read);
        }
        Ok(GoalReader {
            user_id: user_id.to_owned(),
            containers,
        })
    }
}

/// What a removal came to: 403 for one who may not.
/// Who removes a goal or a check-in: a user, who manages the workspace as its administrator.
fn remover((user_id, role): (&str, WorkspaceRole)) -> GoalRemover<'_> {
    GoalRemover {
        user_id,
        manages: role == WorkspaceRole::Admin,
    }
}

fn removed(removal: GoalRemoval) -> Result<(), AppError> {
    match removal {
        GoalRemoval::Removed => Ok(()),
        GoalRemoval::NotAllowed => Err(AppError::forbidden(
            "only its owner, its author or an administrator of the workspace removes it",
        )),
    }
}
