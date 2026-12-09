//! Making, changing and removing goals, each under the workspace's row held first.

use fvoci_model::goal::{GOALS_KEPT_PER_WORKSPACE, GOALS_PER_WORKSPACE, Goal, GoalChange, NewGoal};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::{active_goals, find_goal};
use crate::Store;
use crate::db::{Id, LockRank, OptId, OptTime, Param, RowLock, Scope, Time};
use crate::error::StoreError;

/// What came of asking to remove a goal or a check-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalRemoval {
    /// It is gone.
    Removed,
    /// It is there, and the one who asked may not remove it.
    NotAllowed,
}

/// What came of asking to change a goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalUpdate {
    /// The goal as saved.
    Updated(Box<Goal>),
    /// The goal is there, and the one who asked may not change who owns it.
    NotAllowed,
}

/// Who asks to change or remove a goal or a check-in: a goal's owner changes and a goal
/// goes at the word of its owner, its maker or one who manages the workspace; a check-in
/// goes at its author's or the manager's.
#[derive(Debug, Clone, Copy)]
pub struct GoalActor<'a> {
    /// The user who asks.
    pub user_id: &'a str,
    /// Whether they manage the workspace (its administrator).
    pub manages: bool,
}

impl Store {
    /// Makes the goal `new` in `workspace_id`, by `creator_id`, last among its goals.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace is not in use,
    /// [`StoreError::Refused`] if the workspace has its goals' fill, the owner is no
    /// member of it or the parent no goal of it at the top, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn create_goal(
        &self,
        workspace_id: &str,
        creator_id: &str,
        new: &NewGoal,
    ) -> Result<Goal, StoreError> {
        if !is_id(workspace_id) || !is_id(creator_id) {
            return Err(StoreError::not_found("workspace"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let (active, kept) = counts(scope, workspace_id).await?;
            if active >= GOALS_PER_WORKSPACE || kept >= GOALS_KEPT_PER_WORKSPACE {
                return Err(full());
            }
            let owner = new.owner_user_id.as_deref().unwrap_or(creator_id);
            check_owner(scope, workspace_id, owner, creator_id).await?;
            if let Some(parent) = new.parent_goal_id.as_deref() {
                check_parent(scope, workspace_id, None, parent).await?;
            }
            let now = scope.now_millis();
            let goal = Goal {
                id: new_id(),
                workspace_id: workspace_id.to_owned(),
                parent_goal_id: new.parent_goal_id.clone(),
                owner_user_id: owner.to_owned(),
                created_by: creator_id.to_owned(),
                title: new.title.clone(),
                description: new.description.clone(),
                period_label: new.period_label.clone(),
                start_date: new.start_date.clone(),
                due_date: new.due_date.clone(),
                status: new.status,
                sort_order: next_order(scope, workspace_id).await?,
                archived_at: None,
                created_at: now,
                updated_at: now,
            };
            insert_goal(scope, &goal).await?;
            Ok(goal)
        })
        .await
    }

    /// Changes the goal `goal_id` of `workspace_id` as `change` says, at the word of `by`:
    /// changing who owns the goal is allowed to its current owner, its maker, an
    /// administrator of the workspace, or any member when its current owner is no longer
    /// an active non-guest member.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal,
    /// [`StoreError::Refused`] for days out of order, an owner who is no member, a
    /// parent that would make the alignment deeper than two or a cycle, or a goal
    /// brought back to a workspace at its fill, and [`StoreError::Database`] if a
    /// statement fails.
    pub async fn update_goal(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: GoalActor<'_>,
        change: &GoalChange,
    ) -> Result<GoalUpdate, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let current = find_goal(scope, workspace_id, goal_id).await?;
            let mut next = change.apply(&current)?;
            if let Some(owner) = change.owner_user_id.as_deref()
                && owner != current.owner_user_id
            {
                let may_reassign = by.manages
                    || current.owner_user_id == by.user_id
                    || current.created_by == by.user_id
                    || !is_active_member(scope, workspace_id, &current.owner_user_id).await?;
                if !may_reassign {
                    return Ok(GoalUpdate::NotAllowed);
                }
                check_owner(scope, workspace_id, owner, by.user_id).await?;
            }
            if let Some(Some(parent)) = &change.parent_goal_id
                && current.parent_goal_id.as_deref() != Some(parent.as_str())
            {
                check_parent(scope, workspace_id, Some(goal_id), parent).await?;
            }
            let now = scope.now_millis();
            match (change.archived, current.archived_at) {
                (Some(true), None) => next.archived_at = Some(now),
                (Some(false), Some(_)) => {
                    if active_goals(scope, workspace_id).await? >= GOALS_PER_WORKSPACE {
                        return Err(full());
                    }
                    next.archived_at = None;
                }
                _ => {}
            }
            next.updated_at = now;
            save_goal(scope, &next).await?;
            Ok(GoalUpdate::Updated(Box::new(next)))
        })
        .await
    }

    /// Removes the goal `goal_id` of `workspace_id` with its key results and check-ins,
    /// if `by` may; the goals aligned under it stay, at the top.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_goal(
        &self,
        workspace_id: &str,
        goal_id: &str,
        by: GoalActor<'_>,
    ) -> Result<GoalRemoval, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let goal = find_goal(scope, workspace_id, goal_id).await?;
            if !(by.manages || goal.owner_user_id == by.user_id || goal.created_by == by.user_id) {
                return Ok(GoalRemoval::NotAllowed);
            }
            let mut sql = scope.sql("DELETE FROM goals WHERE org_id = ");
            sql.changing_no_access()
                .bind(scope.org()?)
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND id = ", Id(goal_id));
            scope.execute(sql).await?;
            Ok(GoalRemoval::Removed)
        })
        .await
    }
}

/// Holds the row of `workspace_id`, in use, against every other write of its goals.
pub(super) async fn hold_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM workspaces WHERE id = ");
    sql.bind(Id(workspace_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND deleted_at IS NULL");
    sql.push_lock(scope.row_lock(LockRank::Workspace, workspace_id, RowLock::NoKeyUpdate));
    if scope.fetch_optional(sql).await?.is_none() {
        return Err(StoreError::not_found("workspace"));
    }
    Ok(())
}

/// The refusal of a goal past the workspace's fill.
fn full() -> StoreError {
    let mut refused = Refusals::new();
    refused.refuse_at(
        "",
        RefusalReason::Invalid,
        format!(
            "a workspace has at most {GOALS_PER_WORKSPACE} goals under way and \
             {GOALS_KEPT_PER_WORKSPACE} in all; archive or remove one first"
        ),
    );
    StoreError::Refused(refused)
}

/// The goals of the workspace not archived, and all of them.
async fn counts(scope: &mut Scope<'_>, workspace_id: &str) -> Result<(usize, usize), StoreError> {
    let mut sql = scope.sql(
        "SELECT count(*) FILTER (WHERE archived_at IS NULL), count(*) FROM goals WHERE org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id));
    let (active, kept): (i64, i64) = scope.first(sql).await?.unwrap_or_default();
    let size = |count: i64| usize::try_from(count).unwrap_or(usize::MAX);
    Ok((size(active), size(kept)))
}

/// Whether `user_id` is an active non-guest member of `workspace_id`.
async fn is_active_member(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT 1 FROM workspace_members AS m JOIN users AS u ON u.id = m.user_id \
         WHERE m.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND m.org_id = ", scope.org()?)
        .push_bind(" AND m.user_id = ", Id(user_id))
        .push(" AND m.role <> 'guest' AND u.deleted_at IS NULL AND u.erased_at IS NULL");
    scope.exists(sql).await
}

/// Refuses an owner who is neither the one writing nor a member of the workspace who is
/// no guest. A goal is the workspace's, so its owner reads it as the members do.
async fn check_owner(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    owner: &str,
    writer: &str,
) -> Result<(), StoreError> {
    if owner == writer || is_active_member(scope, workspace_id, owner).await? {
        return Ok(());
    }
    let mut refused = Refusals::new();
    refused.refuse(
        "ownerUserId",
        RefusalReason::Invalid,
        "the owner is a member of the workspace",
    );
    Err(StoreError::Refused(refused))
}

/// Refuses a parent that is no goal of the workspace at the top, or under which the
/// goal `goal_id` would make the alignment deeper than two: a goal with goals under it
/// is aligned under none. With depth two at most, no cycle but a goal under itself can
/// be made, and that is refused too.
async fn check_parent(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal_id: Option<&str>,
    parent: &str,
) -> Result<(), StoreError> {
    let refuse = |detail: &str| {
        let mut refused = Refusals::new();
        refused.refuse("parentGoalId", RefusalReason::Invalid, detail);
        Err(StoreError::Refused(refused))
    };
    if goal_id == Some(parent) {
        return refuse("a goal is not aligned under itself");
    }
    let parent_goal = match find_goal(scope, workspace_id, parent).await {
        Ok(goal) => goal,
        Err(StoreError::NotFound(_)) => return refuse("no goal of the workspace"),
        Err(error) => return Err(error),
    };
    if parent_goal.parent_goal_id.is_some() {
        return refuse("a goal is aligned under a goal at the top: two levels at most");
    }
    if let Some(goal_id) = goal_id {
        let mut sql = scope.sql("SELECT 1 FROM goals WHERE org_id = ");
        sql.bind(scope.org()?)
            .push_bind(" AND workspace_id = ", Id(workspace_id))
            .push_bind(" AND parent_goal_id = ", Id(goal_id));
        if scope.exists(sql).await? {
            return refuse("a goal with goals under it stays at the top: two levels at most");
        }
    }
    Ok(())
}

/// The place after the last goal of the workspace.
async fn next_order(scope: &mut Scope<'_>, workspace_id: &str) -> Result<i64, StoreError> {
    let mut sql = scope.sql("SELECT COALESCE(max(sort_order), -1) FROM goals WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id));
    let last: i64 = scope.first(sql).await?.unwrap_or(-1);
    Ok(last.saturating_add(1))
}

async fn insert_goal(scope: &mut Scope<'_>, goal: &Goal) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO goals (id, org_id, workspace_id, parent_goal_id, owner_user_id, \
         created_by, title, description, period_label, start_date, due_date, status, \
         sort_order, archived_at, created_at, updated_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&goal.id))
        .push_bind(", ", scope.org()?)
        .push_bind(", ", Id(&goal.workspace_id))
        .push_bind(", ", OptId(goal.parent_goal_id.as_deref().unwrap_or("")))
        .push_bind(", ", Id(&goal.owner_user_id))
        .push_bind(", ", Id(&goal.created_by))
        .push_bind(", ", goal.title.as_str())
        .push_bind(", ", goal.description.as_str())
        .push_bind(", ", goal.period_label.as_str())
        .push_bind(", ", Param::OptText(goal.start_date.clone()))
        .push_bind(", ", Param::OptText(goal.due_date.clone()))
        .push_bind(", ", goal.status.as_str())
        .push_bind(", ", goal.sort_order)
        .push_bind(", ", OptTime(goal.archived_at))
        .push_bind(", ", Time(goal.created_at))
        .push_bind(", ", Time(goal.updated_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn save_goal(scope: &mut Scope<'_>, goal: &Goal) -> Result<(), StoreError> {
    let mut sql = scope.sql("UPDATE goals SET parent_goal_id = ");
    sql.changing_no_access()
        .bind(OptId(goal.parent_goal_id.as_deref().unwrap_or("")))
        .push_bind(", owner_user_id = ", Id(&goal.owner_user_id))
        .push_bind(", title = ", goal.title.as_str())
        .push_bind(", description = ", goal.description.as_str())
        .push_bind(", period_label = ", goal.period_label.as_str())
        .push_bind(", start_date = ", Param::OptText(goal.start_date.clone()))
        .push_bind(", due_date = ", Param::OptText(goal.due_date.clone()))
        .push_bind(", status = ", goal.status.as_str())
        .push_bind(", sort_order = ", goal.sort_order)
        .push_bind(", archived_at = ", OptTime(goal.archived_at))
        .push_bind(", updated_at = ", Time(goal.updated_at))
        .push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND workspace_id = ", Id(&goal.workspace_id))
        .push_bind(" AND id = ", Id(&goal.id));
    scope.execute(sql).await?;
    Ok(())
}
