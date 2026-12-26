//! The weekly check-ins of a goal: posted with a snapshot of its progress, which gives
//! the goal its light, paged newest first, and removed.

use std::collections::HashMap;

use fvoci_model::goal::{
    CHECKINS_PER_GOAL, CheckinCursor, Goal, GoalCheckin, GoalCheckinPage, GoalStatus,
    KeyResultChange, NewGoalCheckin, PostedGoalCheckin, goal_percent,
};
use fvoci_model::{RefusalReason, Refusals, is_id, new_id};

use super::decode::CHECKIN_COLUMNS;
use super::key_results::{change_held, sync};
use super::rollup::Sources;
use super::views::{assemble, key_result_view, key_results_of};
use super::write::{GoalActor, GoalRemoval, hold_workspace};
use super::{GoalReader, checkins_before, find_goal};
use crate::Store;
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

impl Store {
    /// Posts the check-in `new` of the goal `goal_id` of `workspace_id` by `author`:
    /// in one transaction, the live values of its key results that `author` reads are
    /// synced, its progress is taken from them (or from `new` without key results),
    /// and the goal takes the check-in's light as its status.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal,
    /// [`StoreError::Refused`] if the goal is archived or dropped or keeps its check-ins'
    /// fill,
    /// and [`StoreError::Database`] if a statement fails.
    pub async fn post_goal_checkin(
        &self,
        workspace_id: &str,
        goal_id: &str,
        new: &NewGoalCheckin,
        author: &GoalReader,
    ) -> Result<PostedGoalCheckin, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) || !is_id(&author.user_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.transaction(async |scope| post(scope, workspace_id, goal_id, None, new, author).await)
            .await
    }

    /// As [`Store::post_goal_checkin`], the key result `key_result_id` of the goal changed
    /// as `change` says first, in the same transaction: the check-in keeps the progress
    /// with it, and one that is refused leaves the key result as it was. For a change of
    /// its value, which moves no source.
    ///
    /// # Errors
    ///
    /// As [`Store::post_goal_checkin`]; also [`StoreError::NotFound`] if the goal has no
    /// such key result, and [`StoreError::Refused`] for a change of it refused, as of the
    /// value of one that is read from its source.
    pub async fn post_goal_checkin_changing(
        &self,
        workspace_id: &str,
        goal_id: &str,
        (key_result_id, change): (&str, &KeyResultChange),
        new: &NewGoalCheckin,
        author: &GoalReader,
    ) -> Result<PostedGoalCheckin, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) || !is_id(&author.user_id) {
            return Err(StoreError::not_found("goal"));
        }
        let first = Some((key_result_id, change));
        self.transaction(async |scope| post(scope, workspace_id, goal_id, first, new, author).await)
            .await
    }

    /// A page of the check-ins of the goal `goal_id` of `workspace_id`, newest first:
    /// at most `limit`, from after `cursor`, and the cursor of the next page if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn goal_checkins(
        &self,
        workspace_id: &str,
        goal_id: &str,
        cursor: Option<&CheckinCursor>,
        limit: u32,
    ) -> Result<GoalCheckinPage, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            find_goal(scope, workspace_id, goal_id).await?;
            let mut checkins =
                checkins_before(scope, workspace_id, goal_id, cursor, i64::from(limit) + 1).await?;
            let more = checkins.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            checkins.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| checkins.last().map(CheckinCursor::after))
                .flatten();
            Ok(GoalCheckinPage {
                checkins,
                next_cursor,
            })
        })
        .await
    }

    /// Removes the check-in `checkin_id` of `workspace_id`, if `by` may. The goal keeps
    /// the status it has.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such check-in, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn delete_goal_checkin(
        &self,
        workspace_id: &str,
        goal_id: &str,
        checkin_id: &str,
        by: GoalActor<'_>,
    ) -> Result<GoalRemoval, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) || !is_id(checkin_id) {
            return Err(StoreError::not_found("check-in"));
        }
        self.transaction(async |scope| {
            hold_workspace(scope, workspace_id).await?;
            let mut sql = scope.sql([
                "SELECT ",
                CHECKIN_COLUMNS,
                " FROM goal_checkins AS c WHERE c.org_id = ",
            ]);
            sql.bind(scope.org()?)
                .push_bind(" AND c.workspace_id = ", Id(workspace_id))
                .push_bind(" AND c.goal_id = ", Id(goal_id))
                .push_bind(" AND c.id = ", Id(checkin_id));
            let checkin: GoalCheckin = scope
                .first(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("check-in"))?;
            if !by.manages && checkin.author_id != by.user_id {
                return Ok(GoalRemoval::NotAllowed);
            }
            let mut sql = scope.sql("DELETE FROM goal_checkins WHERE org_id = ");
            sql.changing_no_access()
                .bind(scope.org()?)
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND id = ", Id(checkin_id));
            scope.execute(sql).await?;
            Ok(GoalRemoval::Removed)
        })
        .await
    }
}

/// Posts the check-in `new` within a transaction: the workspace's row held, the goal
/// taking one more, the key result `first` names changed, and the progress then taken.
async fn post(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal_id: &str,
    first: Option<(&str, &KeyResultChange)>,
    new: &NewGoalCheckin,
    author: &GoalReader,
) -> Result<PostedGoalCheckin, StoreError> {
    hold_workspace(scope, workspace_id).await?;
    let mut goal = find_goal(scope, workspace_id, goal_id).await?;
    refuse_unless_open(scope, &goal).await?;
    if let Some((key_result_id, change)) = first {
        change_held(scope, workspace_id, (goal_id, key_result_id), change).await?;
    }
    let latest = checkins_before(scope, workspace_id, goal_id, None, 1)
        .await?
        .pop();
    let krs = key_results_of(scope, &[goal_id]).await?;
    let goals = HashMap::from([(goal.id.clone(), goal.clone())]);
    let sources = Sources::read(scope, workspace_id, &goals, &krs, author).await?;
    let now = scope.now_millis();
    let mut views = Vec::with_capacity(krs.len());
    for mut kr in krs {
        if let Some(live) = sources.live_value(&goal, &kr, author) {
            kr.current_value = live;
            kr.synced_at = Some(now);
            sync(scope, workspace_id, &kr).await?;
        }
        views.push(key_result_view(&goal, &kr, author, &sources));
    }
    let fallback = new
        .progress_percent
        .or(latest.as_ref().map(|checkin| checkin.progress_percent))
        .unwrap_or(0);
    let checkin = GoalCheckin {
        id: new_id(),
        goal_id: goal_id.to_owned(),
        author_id: author.user_id.clone(),
        status: new.status,
        progress_percent: goal_percent(&views, fallback),
        progress_note: new.progress_note.clone(),
        blockers_note: new.blockers_note.clone(),
        next_focus_note: new.next_focus_note.clone(),
        created_at: now,
    };
    insert(scope, workspace_id, &checkin).await?;
    goal.status = GoalStatus::from(checkin.status);
    goal.updated_at = now;
    let mut sql = scope.sql("UPDATE goals SET status = ");
    sql.changing_no_access()
        .bind(goal.status.as_str())
        .push_bind(", updated_at = ", Time(now))
        .push_bind(" WHERE org_id = ", scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id))
        .push_bind(" AND id = ", Id(goal_id));
    scope.execute(sql).await?;
    let goal = assemble(goal, views, Some(checkin.clone()), now);
    Ok(PostedGoalCheckin { checkin, goal })
}

/// Refuses a check-in of an archived or dropped goal, or of one that keeps its check-ins'
/// fill.
async fn refuse_unless_open(scope: &mut Scope<'_>, goal: &Goal) -> Result<(), StoreError> {
    let mut refused = Refusals::new();
    if goal.archived_at.is_some() {
        refused.refuse_at(
            "",
            RefusalReason::Invalid,
            "an archived goal takes no check-ins",
        );
        return Err(StoreError::Refused(refused));
    }
    // A check-in's light becomes the goal's status, and no light is `dropped`: one would
    // bring the goal back under way without anyone choosing to.
    if goal.status == GoalStatus::Dropped {
        refused.refuse_at(
            "",
            RefusalReason::Invalid,
            "a dropped goal takes no check-ins; take it up again first",
        );
        return Err(StoreError::Refused(refused));
    }
    let mut sql = scope.sql("SELECT count(*) FROM goal_checkins WHERE org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(&goal.workspace_id))
        .push_bind(" AND goal_id = ", Id(&goal.id));
    let count: i64 = scope.first(sql).await?.unwrap_or_default();
    if usize::try_from(count).unwrap_or(usize::MAX) >= CHECKINS_PER_GOAL {
        refused.refuse_at(
            "",
            RefusalReason::Invalid,
            format!("a goal keeps at most {CHECKINS_PER_GOAL} check-ins; remove old ones first"),
        );
        return Err(StoreError::Refused(refused));
    }
    Ok(())
}

async fn insert(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    checkin: &GoalCheckin,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO goal_checkins (id, org_id, workspace_id, goal_id, author_id, status, \
         progress_percent, progress_note, blockers_note, next_focus_note, created_at) VALUES (",
    );
    sql.changing_no_access()
        .bind(Id(&checkin.id))
        .push_bind(", ", scope.org()?)
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Id(&checkin.goal_id))
        .push_bind(", ", Id(&checkin.author_id))
        .push_bind(", ", checkin.status.as_str())
        .push_bind(", ", i64::from(checkin.progress_percent))
        .push_bind(", ", checkin.progress_note.as_str())
        .push_bind(", ", checkin.blockers_note.as_str())
        .push_bind(", ", checkin.next_focus_note.as_str())
        .push_bind(", ", Time(checkin.created_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}
