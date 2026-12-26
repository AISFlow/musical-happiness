//! The goals of a workspace as the server serves them, each request for its caller: a
//! key result is read live only from a container the caller reads
//! ([`App::readable_workspace_containers`]), and shown with the value last synced
//! otherwise.
//!
//! A goal is the workspace's: no broadcast, webhook, search index or AI of the server
//! reads it, so a personal space's goals stay its owner's. Besides the workspace's
//! routes, the MCP tools `list_goals` and `record_goal_checkin` reach it, for a token
//! its owner let into the workspace.

use std::collections::HashMap;

use fvoci_model::goal::{
    CheckinCursor, GoalChange, GoalCheckinPage, GoalDetail, GoalFilter, GoalList, GoalView,
    KeyResultChange, KeyResultView, NewGoal, NewGoalCheckin, NewKeyResult, PostedGoalCheckin,
};
use fvoci_model::{ContainerKind, WorkspaceRole};
use fvoci_store::goals::{GoalActor, GoalReader, GoalRemoval, GoalUpdate, ReadContainer};

use super::App;
use crate::auth::now_millis;
use crate::error::AppError;

impl App {
    /// The goals of `workspace_id` that `filter` asks for, as `by` reads them.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub async fn list_goals(
        &self,
        workspace_id: &str,
        by: (&str, WorkspaceRole),
        filter: &GoalFilter,
    ) -> Result<GoalList, AppError> {
        let reader = self.goal_reader(workspace_id, by).await?;
        Ok(self
            .store()
            .list_goals(workspace_id, filter, &reader, now_millis())
            .await?)
    }

    /// One goal of `workspace_id` with its alignment and history, as `by` reads it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, and the store's error if a query
    /// fails.
    pub async fn goal_detail(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: (&str, WorkspaceRole),
    ) -> Result<GoalDetail, AppError> {
        let reader = self.goal_reader(workspace_id, by).await?;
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
        Ok(GoalView {
            progress_percent: 0,
            needs_checkin: goal.needs_checkin(None, goal.created_at),
            goal,
            key_results: Vec::new(),
            latest_checkin: None,
        })
    }

    /// Changes the goal `goal_id` of `workspace_id`, at the word of `by`, and shows it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 403 if `by` may not reassign who
    /// owns it, 400 for a change refused, and the store's error if a statement fails.
    pub async fn patch_goal(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: (&str, WorkspaceRole),
        change: &GoalChange,
    ) -> Result<GoalView, AppError> {
        match self
            .store()
            .update_goal(workspace_id, goal_id, actor(by), change)
            .await?
        {
            GoalUpdate::Updated(_) => Ok(self.goal_detail(workspace_id, goal_id, by).await?.view),
            GoalUpdate::NotAllowed => Err(AppError::forbidden(
                "only its owner, its author or an administrator of the workspace changes who owns it",
            )),
        }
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
                .delete_goal(workspace_id, goal_id, actor(by))
                .await?,
        )
    }

    /// Adds the key result `new` to the goal `goal_id`, as `by` writes it: a board it
    /// reads is one they read.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 400 for a board the caller does
    /// not read or a goal at its fill, and the store's error if a statement fails.
    pub async fn create_key_result(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: (&str, WorkspaceRole),
        new: &NewKeyResult,
    ) -> Result<KeyResultView, AppError> {
        let writer = if new.source.is_live() {
            self.goal_reader(workspace_id, by).await?
        } else {
            GoalReader {
                user_id: by.0.to_owned(),
                containers: HashMap::new(),
            }
        };
        Ok(self
            .store()
            .create_key_result(workspace_id, goal_id, new, &writer)
            .await?)
    }

    /// Changes the key result `key_result_id` of the goal `goal_id`, as `by` writes it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the goal has no such key result, 400 for a change refused, and the
    /// store's error if a statement fails.
    pub async fn patch_key_result(
        &self,
        workspace_id: &str,
        (goal_id, key_result_id): (&str, &str),
        by: (&str, WorkspaceRole),
        change: &KeyResultChange,
    ) -> Result<KeyResultView, AppError> {
        let writer = self.goal_reader(workspace_id, by).await?;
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

    /// Posts the check-in `new` of the goal `goal_id` by `by`: the progress it keeps is
    /// the goal's as they read it.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such goal, 400 for an archived goal, and the
    /// store's error if a statement fails.
    pub async fn post_goal_checkin(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: (&str, WorkspaceRole),
        new: &NewGoalCheckin,
    ) -> Result<PostedGoalCheckin, AppError> {
        let author = self.goal_reader(workspace_id, by).await?;
        Ok(self
            .store()
            .post_goal_checkin(workspace_id, goal_id, new, &author)
            .await?)
    }

    /// As [`App::post_goal_checkin`], a key result of the goal changed first with it: both
    /// are written, or neither. For the MCP server's check-in, which sets a value.
    ///
    /// # Errors
    ///
    /// As [`App::post_goal_checkin`]; also 404 if the goal has no such key result, and 400
    /// for a change of it refused.
    pub(crate) async fn post_goal_checkin_changing(
        &self,
        workspace_id: &str,
        (goal_id, key_result_id): (&str, &str),
        by: (&str, WorkspaceRole),
        (change, new): (&KeyResultChange, &NewGoalCheckin),
    ) -> Result<PostedGoalCheckin, AppError> {
        let author = self.goal_reader(workspace_id, by).await?;
        let first = (key_result_id, change);
        Ok(self
            .store()
            .post_goal_checkin_changing(workspace_id, goal_id, first, new, &author)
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
                .delete_goal_checkin(workspace_id, goal_id, checkin_id, actor(by))
                .await?,
        )
    }

    /// Every linked container of `workspace_id` that `user_id` reads, read in one query
    /// ([`App::readable_workspace_containers`]): boards, wikis, courses and trips they
    /// read (never templates, never diaries, never private containers they do not read).
    async fn goal_reader(
        &self,
        workspace_id: &str,
        (user_id, role): (&str, WorkspaceRole),
    ) -> Result<GoalReader, AppError> {
        let readable = self
            .readable_workspace_containers(user_id, workspace_id, role)
            .await?;
        let containers = readable
            .into_iter()
            .map(|container| {
                let read = ReadContainer {
                    is_board: container.kind == ContainerKind::Board && !container.is_template,
                    title: container.title,
                };
                (container.id, read)
            })
            .collect();
        Ok(GoalReader {
            user_id: user_id.to_owned(),
            containers,
        })
    }
}

/// Who changes or removes a goal or a check-in: a user, and whether they administer the
/// workspace.
fn actor((user_id, role): (&str, WorkspaceRole)) -> GoalActor<'_> {
    GoalActor {
        user_id,
        manages: role == WorkspaceRole::Admin,
    }
}

/// What a removal came to: 403 for one who may not.
fn removed(removal: GoalRemoval) -> Result<(), AppError> {
    match removal {
        GoalRemoval::Removed => Ok(()),
        GoalRemoval::NotAllowed => Err(AppError::forbidden(
            "only its owner, its author or an administrator of the workspace removes it",
        )),
    }
}
