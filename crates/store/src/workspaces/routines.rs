//! The routines of a workspace (`routines`) and its members' days of them
//! (`routine_logs`).
//!
//! Every statement names the handle's organization (`org_wall` keeps the rest out) and
//! one workspace. A member reads and writes their own days alone; a team's counts and
//! rows read values of the workspace's members who are no guests, never notes.

mod decode;
mod write;

pub(crate) use write::forget_routine_logs;

use fvoci_model::is_id;
use fvoci_model::routine::{
    ROUTINE_PARTICIPANTS_MAX, ROUTINES_MAX_TOTAL, Routine, RoutineDay, RoutineReads,
    RoutineTeamCount, RoutineWeek, RoutineWindow,
};

use crate::Store;
use crate::db::{Id, Param, Scope, Sql};
use crate::error::StoreError;

const ROUTINE_COLUMNS: &str = "\
    r.id, r.workspace_id, r.created_by, r.title, r.icon, r.color, r.kind, r.unit, \
    r.target_value, CAST(r.target_days_per_week AS BIGINT), CAST(r.sort_order AS BIGINT), \
    r.archived_at, r.created_at, r.updated_at";

/// Whether the day of a log `l` of a routine `r` is done, in SQL.
const DONE: &str =
    "(CASE WHEN r.kind = 'check' THEN l.value > 0 ELSE l.value >= r.target_value END)";

/// The Monday of the ISO week of a log `l`, as a `date`; free of the session's time zone.
const MONDAY: &str = "(CAST(l.log_date AS date) - (CAST(EXTRACT(ISODOW FROM CAST(l.log_date AS date)) AS integer) - 1))";

impl Store {
    /// The routines of `workspace_id` with the days and weekly counts of `user_id` over
    /// `window`, and in a shared workspace the team's counts, all read in one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if a query fails.
    pub async fn read_routines(
        &self,
        workspace_id: &str,
        user_id: &str,
        window: &RoutineWindow,
    ) -> Result<RoutineReads, StoreError> {
        if !is_id(workspace_id)
            || !is_id(user_id)
            || window.only.as_deref().is_some_and(|id| !is_id(id))
        {
            return Ok(RoutineReads::default());
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let org = scope.org()?;
            let routines = list_routines(scope, workspace_id, org.clone(), window).await?;
            let days = own_days(scope, workspace_id, user_id, org.clone(), window).await?;
            let weeks = own_weeks(scope, workspace_id, user_id, org.clone(), window).await?;
            let active: Vec<&str> = routines
                .iter()
                .filter(|routine| routine.archived_at.is_none())
                .map(|routine| routine.id.as_str())
                .collect();
            let team = match window.team_since.as_deref() {
                Some(since) if !active.is_empty() => {
                    team_counts(scope, workspace_id, org, &active, since, &window.today).await?
                }
                _ => Vec::new(),
            };
            Ok(RoutineReads {
                routines,
                days,
                weeks,
                team,
            })
        })
        .await
    }

    /// One routine of `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when the workspace has no such routine.
    pub async fn routine(
        &self,
        workspace_id: &str,
        routine_id: &str,
    ) -> Result<Routine, StoreError> {
        if !is_id(workspace_id) || !is_id(routine_id) {
            return Err(StoreError::not_found("routine"));
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            fetch_routine(scope, workspace_id, routine_id, org).await
        })
        .await
    }

    /// The values of the members of `workspace_id` who are no guests and logged
    /// `routine_id` from `since` to `today`: those of the
    /// [`ROUTINE_PARTICIPANTS_MAX`] most recently active, the most recent first, each
    /// one's days oldest first. No notes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] when the workspace has no such routine, or it is
    /// archived.
    pub async fn routine_team_days(
        &self,
        workspace_id: &str,
        routine_id: &str,
        since: &str,
        today: &str,
    ) -> Result<(Routine, Vec<RoutineDay>), StoreError> {
        if !is_id(workspace_id) || !is_id(routine_id) {
            return Err(StoreError::not_found("routine"));
        }
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let org = scope.org()?;
            let routine = fetch_routine(scope, workspace_id, routine_id, org.clone()).await?;
            if routine.archived_at.is_some() {
                return Err(StoreError::not_found("routine"));
            }
            let mut sql = scope.sql(
                "WITH people AS (SELECT l.user_id, MAX(l.log_date) AS last_day \
                 FROM routine_logs AS l JOIN workspace_members AS m \
                 ON m.org_id = l.org_id AND m.workspace_id = l.workspace_id \
                 AND m.user_id = l.user_id WHERE l.org_id = ",
            );
            sql.bind(org.clone())
                .push_bind(" AND l.workspace_id = ", Id(workspace_id))
                .push_bind(" AND l.routine_id = ", Id(routine_id))
                .push_bind(" AND l.log_date >= ", since)
                .push_bind(" AND l.log_date <= ", today)
                .push(" AND m.role <> 'guest' GROUP BY l.user_id ORDER BY last_day DESC, l.user_id")
                .push_bind(" LIMIT ", ROUTINE_PARTICIPANTS_MAX)
                .push(
                    ") SELECT l.routine_id, l.user_id, l.log_date, l.value, '' \
                     FROM routine_logs AS l JOIN people AS p ON p.user_id = l.user_id \
                     WHERE l.org_id = ",
                )
                .bind(org)
                .push_bind(" AND l.routine_id = ", Id(routine_id))
                .push_bind(" AND l.log_date >= ", since)
                .push_bind(" AND l.log_date <= ", today)
                .push(" ORDER BY p.last_day DESC, l.user_id, l.log_date");
            let days = scope.all(sql).await?;
            Ok((routine, days))
        })
        .await
    }
}

async fn list_routines(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    org: Param,
    window: &RoutineWindow,
) -> Result<Vec<Routine>, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(ROUTINE_COLUMNS)
        .push(" FROM routines AS r WHERE r.org_id = ")
        .bind(org)
        .push_bind(" AND r.workspace_id = ", Id(workspace_id));
    if window.active_only {
        sql.push(" AND r.archived_at IS NULL");
    }
    only(&mut sql, window);
    sql.push(" ORDER BY (r.archived_at IS NOT NULL), r.sort_order, r.created_at, r.id")
        .push_bind(
            " LIMIT ",
            i64::try_from(ROUTINES_MAX_TOTAL).unwrap_or(i64::MAX),
        );
    scope.all(sql).await
}

/// Narrows a statement over routines `r` to the window's one routine, if it names one.
fn only(sql: &mut Sql, window: &RoutineWindow) {
    if let Some(routine_id) = window.only.as_deref() {
        sql.push_bind(" AND r.id = ", Id(routine_id));
    }
}

pub(super) async fn fetch_routine(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    routine_id: &str,
    org: Param,
) -> Result<Routine, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(ROUTINE_COLUMNS)
        .push(" FROM routines AS r WHERE r.org_id = ")
        .bind(org)
        .push_bind(" AND r.workspace_id = ", Id(workspace_id))
        .push_bind(" AND r.id = ", Id(routine_id));
    scope
        .first(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("routine"))
}

async fn own_days(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    window: &RoutineWindow,
) -> Result<Vec<RoutineDay>, StoreError> {
    let mut sql = scope.sql(
        "SELECT l.routine_id, l.user_id, l.log_date, l.value, l.note \
         FROM routine_logs AS l JOIN routines AS r ON r.org_id = l.org_id AND r.id = l.routine_id \
         WHERE l.org_id = ",
    );
    sql.bind(org)
        .push_bind(" AND l.workspace_id = ", Id(workspace_id))
        .push_bind(" AND l.user_id = ", Id(user_id))
        .push(" AND r.archived_at IS NULL");
    only(&mut sql, window);
    sql.push_bind(" AND ((l.log_date >= ", window.from.as_str())
        .push_bind(" AND l.log_date <= ", window.to.as_str())
        .push_bind(") OR l.log_date = ", window.today.as_str())
        .push(") ORDER BY l.routine_id, l.log_date");
    scope.all(sql).await
}

async fn own_weeks(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
    org: Param,
    window: &RoutineWindow,
) -> Result<Vec<RoutineWeek>, StoreError> {
    let mut sql = scope.sql("SELECT l.routine_id, to_char(");
    sql.push(MONDAY)
        .push(", 'YYYY-MM-DD'), COUNT(*) FILTER (WHERE ")
        .push(DONE)
        .push(
            ")::BIGINT FROM routine_logs AS l \
             JOIN routines AS r ON r.org_id = l.org_id AND r.id = l.routine_id WHERE l.org_id = ",
        )
        .bind(org)
        .push_bind(" AND l.workspace_id = ", Id(workspace_id))
        .push_bind(" AND l.user_id = ", Id(user_id))
        .push(" AND r.archived_at IS NULL");
    only(&mut sql, window);
    sql.push_bind(" AND l.log_date >= ", window.streak_since.as_str())
        .push_bind(" AND l.log_date <= ", window.today.as_str())
        .push(" GROUP BY 1, 2");
    scope.all(sql).await
}

async fn team_counts(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    org: Param,
    routine_ids: &[&str],
    since: &str,
    today: &str,
) -> Result<Vec<RoutineTeamCount>, StoreError> {
    let mut sql = scope.sql(
        "SELECT l.routine_id, COUNT(DISTINCT l.user_id)::BIGINT, \
         (COUNT(DISTINCT l.user_id) FILTER (WHERE l.log_date = ",
    );
    sql.bind(today)
        .push(" AND ")
        .push(DONE)
        .push(
            "))::BIGINT FROM routine_logs AS l \
             JOIN routines AS r ON r.org_id = l.org_id AND r.id = l.routine_id \
             JOIN workspace_members AS m ON m.org_id = l.org_id \
             AND m.workspace_id = l.workspace_id AND m.user_id = l.user_id WHERE l.org_id = ",
        )
        .bind(org)
        .push_bind(" AND l.workspace_id = ", Id(workspace_id))
        .push_bind(" AND l.log_date >= ", since)
        .push_bind(" AND l.log_date <= ", today)
        .push(" AND m.role <> 'guest' AND l.routine_id IN (");
    for (index, routine_id) in routine_ids.iter().enumerate() {
        if index > 0 {
            sql.push(", ");
        }
        sql.bind(Id(routine_id));
    }
    sql.push(") GROUP BY l.routine_id");
    scope.all(sql).await
}
