//! Workspace and account-wide `'Today'` queries (`workspace_today`) plus background
//! `D-1` / due-day card reminder candidates and idempotent delivery (`due_reminder_sent`).

use fvoci_model::goal::TodayGoalCheckin;
use fvoci_model::{
    ContainerKinds, ContainerVisibility, DiaryDate, OrgKind, TimeZone, TodayWorkspaceMeta,
    UserSettings, WorkspaceRole, WorkspaceToday, add_days, day_at,
};

use crate::Store;
use crate::db::{Scope, Sql, SqlFragment};
use crate::error::StoreError;

pub(crate) mod queries;
mod reminders;
mod rows;

/// The titles and live recipient settings a reminder's message uses when it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReminderTitles {
    /// The card's.
    pub card: String,
    /// Its board's.
    pub board: String,
    /// Recipient's current time-zone setting (`"auto"` or an IANA zone name).
    pub user_time_zone: String,
    /// Recipient's current language setting (`"auto"` or a BCP 47 tag).
    pub user_language: String,
}

/// Candidate incomplete assigned card inspected by background `D-1` / due-day reminder sweeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueSoonCardCandidate {
    /// Organization owning the board.
    pub org_id: String,
    /// Whether the owning organization is shared or a personal space.
    pub org_kind: OrgKind,
    /// Workspace owning the board.
    pub workspace_id: String,
    /// Board container identifier.
    pub board_id: String,
    /// Board display title (for reminder emails on shared organizations).
    pub board_title: String,
    /// Card block identifier.
    pub card_id: String,
    /// Card title (for reminder emails on shared organizations).
    pub card_title: String,
    /// Assigned user identifier.
    pub user_id: String,
    /// Assigned user's email address (empty if unset; never mailed for personal spaces).
    pub user_email: String,
    /// Indexed `YYYY-MM-DD` date (`blocks.due_date`).
    pub due_date: String,
    /// Exact due timestamp in milliseconds (`blocks.due_at`), if the property holds
    /// a timestamp rather than a calendar date.
    pub due_millis: Option<i64>,
    /// User's configured time-zone setting (`"auto"` or an IANA zone name).
    pub user_time_zone: String,
    /// User's configured language setting (`"auto"` or a BCP 47 tag).
    pub user_language: String,
}

/// Time window parameters for evaluating `'Today'` in a workspace.
pub struct TodayWindow<'a, F> {
    /// Caller's current calendar day (`YYYY-MM-DD`).
    pub today: DiaryDate,
    /// Upper bound calendar day (`YYYY-MM-DD`) for due-soon cards (e.g. `today + 1 day`).
    pub soon_date: &'a str,
    /// Upper bound SQL `due_date` (`YYYY-MM-DD`) accounting for UTC+14/UTC-12 offset on
    /// timestamp due dates (`soon_date + 1 day`).
    pub sql_max_due_date: &'a str,
    /// Current epoch milliseconds (lower bound for upcoming meetings).
    pub now_millis: i64,
    /// Upper bound epoch milliseconds for upcoming meetings (e.g. `now + 48h`).
    pub meetings_until_millis: i64,
    /// Converts a timestamp `due_millis` into the caller's local `YYYY-MM-DD` date.
    pub day_of_millis: F,
}

impl<F> std::fmt::Debug for TodayWindow<'_, F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TodayWindow")
            .field("today", &self.today)
            .field("soon_date", &self.soon_date)
            .field("sql_max_due_date", &self.sql_max_due_date)
            .field("now_millis", &self.now_millis)
            .field("meetings_until_millis", &self.meetings_until_millis)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Computes the `'Today'` summary for `user_id` inside `workspace_id` on an
    /// organization-scoped handle. Its trips are those of a caller that reaches trips
    /// (`kinds`): a token, which reaches no trip, gets none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] if any query fails.
    pub async fn workspace_today<F>(
        &self,
        workspace_id: &str,
        workspace: TodayWorkspaceMeta,
        user_id: &str,
        window: &TodayWindow<'_, F>,
        kinds: ContainerKinds,
    ) -> Result<WorkspaceToday, StoreError>
    where
        F: Fn(i64) -> Option<String>,
    {
        self.with_conn(async |scope| {
            queries::workspace_today_in(scope, workspace_id, workspace, user_id, window, kinds)
                .await
        })
        .await
    }

    /// Computes due goal check-ins and `'Today'` for `user_id` inside `workspace_id` on
    /// one shared connection checkout and `org_wall` scope.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names no organization, and
    /// [`StoreError::Database`] or [`StoreError::Corrupt`] if any query fails.
    pub async fn workspace_today_with_goals<F>(
        &self,
        workspace_id: &str,
        workspace: TodayWorkspaceMeta,
        user_id: &str,
        window: &TodayWindow<'_, F>,
        kinds: ContainerKinds,
    ) -> Result<(WorkspaceToday, Vec<TodayGoalCheckin>, bool), StoreError>
    where
        F: Fn(i64) -> Option<String>,
    {
        self.with_conn(async |scope| {
            queries::workspace_today_with_goals_in(
                scope,
                workspace_id,
                workspace,
                user_id,
                window,
                kinds,
            )
            .await
        })
        .await
    }

    /// Reads the caller's time-zone settings, workspace/organization metadata, and every
    /// `'Today'` section for `workspace_id` in one single connection checkout.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `workspace_id` does not exist in this org,
    /// [`StoreError::NoOrganization`] if unscoped, and [`StoreError::Database`] on failure.
    pub async fn workspace_today_for_user<E>(
        &self,
        workspace_id: &str,
        user_id: &str,
        now_millis: i64,
        meetings_until_millis: i64,
        kinds: ContainerKinds,
        resolve_tz: impl FnOnce(&UserSettings) -> Result<(TimeZone, DiaryDate), E>,
    ) -> Result<Result<WorkspaceToday, E>, StoreError> {
        self.with_conn(async |scope| {
            let settings = crate::users::stored_settings(scope, user_id).await?;
            let (tz, today) = match resolve_tz(&settings) {
                Ok(resolved) => resolved,
                Err(error) => return Ok(Err(error)),
            };
            let meta = queries::workspace_meta_in(scope, workspace_id).await?;
            let today_str = today.to_string();
            let soon_date = add_days(&today_str, 1).unwrap_or_else(|| today_str.clone());
            let sql_max_due_date = add_days(&soon_date, 1).unwrap_or_else(|| soon_date.clone());
            let window = TodayWindow {
                today,
                soon_date: &soon_date,
                sql_max_due_date: &sql_max_due_date,
                now_millis,
                meetings_until_millis,
                day_of_millis: |ms| day_at(ms, &tz).or_else(|| day_at(ms, &TimeZone::default())),
            };
            queries::workspace_today_in(scope, workspace_id, meta, user_id, &window, kinds)
                .await
                .map(Ok)
        })
        .await
    }
}

/// Appends the container-readability predicate for board `c`, assignee `ca`, and
/// workspace member `wm`.
pub(super) fn push_board_read_filter(
    sql: &mut Sql,
    scope: &Scope<'_>,
    org_param: Option<crate::db::Param>,
    inherited: &SqlFragment,
) {
    sql.push(" AND ((wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push_bind(" AND c.visibility = ", ContainerVisibility::Open.as_str())
        .push(
            ") OR EXISTS (SELECT 1 FROM container_members AS cm \
             WHERE cm.container_id = c.id AND cm.user_id = ca.user_id",
        )
        .push(&scope.same_organization(&[("cm", "c")]))
        .push(") OR (wm.role <> ")
        .bind(WorkspaceRole::Guest.as_str())
        .push(" AND EXISTS (SELECT 1 FROM ")
        .push(inherited)
        .push(" AS im WHERE im.container_id = c.id AND im.user_id = ca.user_id");
    match org_param {
        Some(org) => {
            sql.push_bind(" AND im.org_id = ", org);
        }
        None => {
            sql.push(" AND im.org_id = w.org_id");
        }
    }
    sql.push(&scope.same_organization(&[("im", "c")]))
        .push(")))");
}
