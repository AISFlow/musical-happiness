//! The objectives of a workspace (`goals`), their key results (`goal_key_results`) and
//! weekly check-ins (`goal_checkins`).
//!
//! Every statement is held to the handle's organization (`org_id` and `org_wall`) and to
//! the workspace named. Every write holds the workspace's row first (`FOR NO KEY
//! UPDATE`), so the caps, the alignment of a goal under another (one level, no cycle) and
//! a check-in's snapshot of the key results are each decided against what no other
//! write of the workspace's goals changes meanwhile. A key result's source is read live
//! only where the reader ([`GoalReader`]) reads it; nothing here leaves the database.

mod checkins;
mod decode;
mod key_results;
mod rollup;
mod views;
mod write;

use std::collections::HashMap;

use fvoci_model::goal::{
    GOAL_HISTORY_POINTS, GOALS_KEPT_PER_WORKSPACE, GOALS_PER_WORKSPACE, Goal, GoalCheckin,
    GoalDetail, GoalFilter, GoalList, GoalProgressPoint, TodayGoalCheckin,
};
use fvoci_model::{TodayWorkspaceMeta, is_id};

use self::decode::{CHECKIN_COLUMNS, GOAL_COLUMNS};
use self::views::view_goals;
pub use self::write::{GoalRemoval, GoalRemover};
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

/// The goals of one workspace's section of Today, at most, and one more to tell there
/// are more.
const TODAY_GOALS_MAX: usize = 100;

/// A container of the workspace that a reader of the goals reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadContainer {
    /// Its title.
    pub title: String,
    /// Whether it is a board (and no template), whose cards a key result may count.
    pub is_board: bool,
}

/// Who reads the goals of a workspace, and what of it they read: the key results whose
/// source they read are shown live, with the source's name; the others show the value
/// last synced.
#[derive(Debug, Clone, Default)]
pub struct GoalReader {
    /// The reader.
    pub user_id: String,
    /// The containers of the workspace the reader reads, by identifier.
    pub containers: HashMap<String, ReadContainer>,
}

impl GoalReader {
    /// Whether the reader reads the container `id`.
    pub(crate) fn reads(&self, id: &str) -> bool {
        self.containers.contains_key(id)
    }

    /// Whether the reader reads the board `id`, whose cards a key result may count.
    pub(crate) fn reads_board(&self, id: &str) -> bool {
        self.containers
            .get(id)
            .is_some_and(|container| container.is_board)
    }

    /// The title of the container `id`, if the reader reads it.
    pub(crate) fn title_of(&self, id: &str) -> Option<&str> {
        self.containers
            .get(id)
            .map(|container| container.title.as_str())
    }
}

impl Store {
    /// The goals of `workspace_id` that `filter` asks for, as `reader` is shown them at
    /// `now`, with the period labels and the count of the goals not archived, read from
    /// one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    pub async fn list_goals(
        &self,
        workspace_id: &str,
        filter: &GoalFilter,
        reader: &GoalReader,
        now: i64,
    ) -> Result<GoalList, StoreError> {
        let empty = || GoalList {
            goals: Vec::new(),
            periods: Vec::new(),
            active_count: 0,
            active_limit: limit_u32(GOALS_PER_WORKSPACE),
        };
        if !is_id(workspace_id) {
            return Ok(empty());
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let mut sql = goals_of(scope, workspace_id)?;
            push_filter(&mut sql, filter);
            sql.push_bind(
                " ORDER BY g.archived_at IS NOT NULL, g.sort_order, g.created_at, g.id LIMIT ",
                // Every goal the workspace keeps: none is cut off the list.
                limit_i64(GOALS_KEPT_PER_WORKSPACE),
            );
            let goals: Vec<Goal> = scope.all(sql).await?;
            let goals = view_goals(scope, workspace_id, goals, reader, now).await?;
            let mut sql = scope.sql(
                "SELECT DISTINCT g.period_label FROM goals AS g WHERE g.archived_at IS NULL \
                 AND g.period_label <> '' AND g.org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND g.workspace_id = ", Id(workspace_id))
                .push(" ORDER BY g.period_label");
            let periods: Vec<String> = scope.all(sql).await?;
            let active_count = active_goals(scope, workspace_id).await?;
            Ok(GoalList {
                goals,
                periods,
                active_count: limit_u32(active_count),
                active_limit: limit_u32(GOALS_PER_WORKSPACE),
            })
        })
        .await
    }

    /// One goal of `workspace_id`, as `reader` is shown it at `now`, with the goals under
    /// it and the progress of its latest check-ins, read from one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the workspace has no such goal, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    pub async fn get_goal(
        &self,
        workspace_id: &str,
        goal_id: &str,
        reader: &GoalReader,
        now: i64,
    ) -> Result<GoalDetail, StoreError> {
        if !is_id(workspace_id) || !is_id(goal_id) {
            return Err(StoreError::not_found("goal"));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let goal = find_goal(scope, workspace_id, goal_id).await?;
            let view = view_goals(scope, workspace_id, vec![goal], reader, now)
                .await?
                .pop()
                .ok_or_else(|| StoreError::not_found("goal"))?;
            let mut sql = scope.sql("SELECT g.id FROM goals AS g WHERE g.org_id = ");
            sql.bind(scope.org()?)
                .push_bind(" AND g.workspace_id = ", Id(workspace_id))
                .push_bind(" AND g.parent_goal_id = ", Id(goal_id))
                .push(" ORDER BY g.sort_order, g.created_at, g.id");
            let child_goal_ids: Vec<String> = scope.all(sql).await?;
            let mut history: Vec<GoalProgressPoint> = checkins_before(
                scope,
                workspace_id,
                goal_id,
                None,
                limit_i64(GOAL_HISTORY_POINTS),
            )
            .await?
            .into_iter()
            .map(|checkin| GoalProgressPoint {
                posted_at: checkin.created_at,
                progress_percent: checkin.progress_percent,
                status: checkin.status,
            })
            .collect();
            history.reverse();
            Ok(GoalDetail {
                view,
                child_goal_ids,
                history,
            })
        })
        .await
    }

    /// The goals of `workspace_id` that `user_id` owns and that ask for a check-in at
    /// `now` ([`Goal::needs_checkin`]), for Today: in the order of the goals, at most
    /// `TODAY_GOALS_MAX`, and whether there are more.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    pub async fn due_goal_checkins(
        &self,
        workspace_id: &str,
        workspace: &TodayWorkspaceMeta,
        user_id: &str,
        now: i64,
    ) -> Result<(Vec<TodayGoalCheckin>, bool), StoreError> {
        if !is_id(workspace_id) || !is_id(user_id) {
            return Ok((Vec::new(), false));
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                GOAL_COLUMNS,
                ", (SELECT max(c.created_at) FROM goal_checkins AS c \
                 WHERE c.org_id = g.org_id AND c.goal_id = g.id) \
                 FROM goals AS g WHERE g.archived_at IS NULL AND g.org_id = ",
            ]);
            sql.bind(scope.org()?)
                .push_bind(" AND g.workspace_id = ", Id(workspace_id))
                .push_bind(" AND g.owner_user_id = ", Id(user_id))
                .push(" ORDER BY g.sort_order, g.created_at, g.id");
            let rows = scope.fetch_all(sql).await?;
            let mut due = Vec::new();
            for row in &rows {
                let goal: Goal = crate::db::FromRow::from_row(row)?;
                let last_checkin_at = row.opt_time(15)?;
                if goal.needs_checkin(last_checkin_at, now) {
                    due.push(TodayGoalCheckin {
                        goal_id: goal.id,
                        title: goal.title,
                        period_label: goal.period_label,
                        status: goal.status,
                        last_checkin_at,
                        workspace: workspace.clone(),
                    });
                }
            }
            let more = due.len() > TODAY_GOALS_MAX;
            due.truncate(TODAY_GOALS_MAX);
            Ok((due, more))
        })
        .await
    }
}

impl Store {
    /// The containers the key results of `workspace_id` read, each once: those the
    /// server asks whether a reader reads, so that a listing asks of no other.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn goal_source_containers(
        &self,
        workspace_id: &str,
    ) -> Result<Vec<String>, StoreError> {
        if !is_id(workspace_id) {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT DISTINCT k.source_container_id FROM goal_key_results AS k \
                 WHERE k.source_container_id IS NOT NULL AND k.org_id = ",
            );
            sql.bind(scope.org()?)
                .push_bind(" AND k.workspace_id = ", Id(workspace_id))
                .push(" ORDER BY k.source_container_id");
            scope.all(sql).await
        })
        .await
    }
}

/// The start of a statement that reads the goals of `workspace_id`, as `g`.
fn goals_of(scope: &Scope<'_>, workspace_id: &str) -> Result<Sql, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        GOAL_COLUMNS,
        " FROM goals AS g WHERE g.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push_bind(" AND g.workspace_id = ", Id(workspace_id));
    Ok(sql)
}

/// What `filter` asks of the goals of [`goals_of`]. A word is looked for by position,
/// never as a pattern, in ASCII lower case as `lower` writes it under the collation `C`.
fn push_filter(sql: &mut Sql, filter: &GoalFilter) {
    if !filter.include_archived {
        sql.push(" AND g.archived_at IS NULL");
    }
    if let Some(period) = filter.period.as_deref() {
        sql.push_bind(" AND g.period_label = ", period);
    }
    if let Some(status) = filter.status {
        sql.push_bind(" AND g.status = ", status.as_str());
    }
    for word in &filter.words {
        let needle = word.to_ascii_lowercase();
        sql.push_bind(
            " AND (strpos(lower(g.title COLLATE \"C\"), ",
            needle.clone(),
        )
        .push_bind(
            ") > 0 OR strpos(lower(g.description COLLATE \"C\"), ",
            needle.clone(),
        )
        .push_bind(
            ") > 0 OR strpos(lower(g.period_label COLLATE \"C\"), ",
            needle,
        )
        .push(") > 0)");
    }
}

/// The goal `goal_id` of `workspace_id`.
pub(super) async fn find_goal(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal_id: &str,
) -> Result<Goal, StoreError> {
    let mut sql = goals_of(scope, workspace_id)?;
    sql.push_bind(" AND g.id = ", Id(goal_id));
    scope
        .first(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("goal"))
}

/// The goals of `workspace_id` that are not archived.
pub(super) async fn active_goals(
    scope: &mut Scope<'_>,
    workspace_id: &str,
) -> Result<usize, StoreError> {
    let mut sql = scope.sql("SELECT count(*) FROM goals WHERE archived_at IS NULL AND org_id = ");
    sql.bind(scope.org()?)
        .push_bind(" AND workspace_id = ", Id(workspace_id));
    let counted: i64 = scope.first(sql).await?.unwrap_or_default();
    Ok(usize::try_from(counted).unwrap_or(usize::MAX))
}

/// At most `limit` check-ins of the goal, newest first, from before `before`.
pub(super) async fn checkins_before(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    goal_id: &str,
    before: Option<&fvoci_model::goal::CheckinCursor>,
    limit: i64,
) -> Result<Vec<GoalCheckin>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        CHECKIN_COLUMNS,
        " FROM goal_checkins AS c WHERE c.org_id = ",
    ]);
    sql.bind(scope.org()?)
        .push_bind(" AND c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.goal_id = ", Id(goal_id));
    if let Some(cursor) = before {
        sql.push(" AND (c.created_at, c.id) < (")
            .bind(crate::db::Time(cursor.created_at))
            .push_bind(", ", Id(&cursor.id))
            .push(")");
    }
    sql.push_bind(" ORDER BY c.created_at DESC, c.id DESC LIMIT ", limit);
    scope.all(sql).await
}

/// A count or a limit of goals as the wire's `u32`.
fn limit_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// A limit of rows as a bound `bigint`.
fn limit_i64(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}
