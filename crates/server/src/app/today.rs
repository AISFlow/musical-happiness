//! Account-wide (`GET /users/me/today`) and single-workspace (`GET /w/{ws}/today`)
//! `'Today'` hub logic.

mod agenda;

use fvoci_model::{
    AccountToday, DiaryDate, OrgKind, Session, TODAY_SECTION_LIMIT, TimeZone, TodayWorkspaceMeta,
    WorkspaceRole, WorkspaceToday, add_days, day_at,
};
use fvoci_store::TodayWindow;

use super::accept_language::time_zone_of;
use super::unit_reviews::day_in;
use super::{App, Device};
use crate::auth::now_millis;
use crate::error::AppError;

/// Window ahead of `now` included in upcoming course meetings on `'Today'` (48 hours).
const MEETINGS_LOOKAHEAD_MILLIS: i64 = 48 * 60 * 60 * 1_000;

impl App {
    /// Returns the `'Today'` hub summary for `user_id` inside `workspace_id`, evaluated
    /// on an organization-scoped handle, of the day it is in the caller's time zone as
    /// [`App::user_today`] reads it for `device`.
    ///
    /// # Errors
    ///
    /// Returns 404 if `workspace_id` does not exist and the store's error if a query
    /// fails.
    pub async fn workspace_today(
        &self,
        workspace_id: &str,
        user_id: &str,
        device: &Device,
    ) -> Result<WorkspaceToday, AppError> {
        let now = now_millis();
        self.store()
            .workspace_today_for_user(
                workspace_id,
                user_id,
                now,
                now.saturating_add(MEETINGS_LOOKAHEAD_MILLIS),
                self.allowed_kinds(),
                |settings| {
                    let tz = time_zone_of(settings, device);
                    let today_str = day_in(now, &tz)?;
                    let today: DiaryDate = today_str
                        .parse()
                        .map_err(|_| AppError::internal("computed today date is invalid"))?;
                    Ok::<_, AppError>((tz, today))
                },
            )
            .await?
    }

    /// Returns the account-wide `'Today'` hub summary across every workspace `session`
    /// currently opens, of the day it is in the caller's time zone as [`App::user_today`]
    /// reads it for `device`, reporting `locked_workspace_count` for workspaces excluded by
    /// unfulfilled SSO or personal-space password requirements.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a query fails.
    pub async fn account_today(
        &self,
        session: &Session,
        device: &Device,
    ) -> Result<AccountToday, AppError> {
        let user_id = session.user_id.as_str();
        let now = now_millis();
        let initial = self
            .store()
            .account_today_workspaces(user_id, session.into())
            .await?;
        let tz = time_zone_of(&initial.settings, device);
        let today_str = day_in(now, &tz)?;
        let today: DiaryDate = today_str
            .parse()
            .map_err(|_| AppError::internal("computed today date is invalid"))?;
        let soon_date = add_days(&today_str, 1).unwrap_or_else(|| today_str.clone());
        let sql_max_due_date = add_days(&soon_date, 1).unwrap_or_else(|| soon_date.clone());
        let window = TodayWindow {
            today,
            soon_date: &soon_date,
            sql_max_due_date: &sql_max_due_date,
            now_millis: now,
            meetings_until_millis: now.saturating_add(MEETINGS_LOOKAHEAD_MILLIS),
            day_of_millis: |ms| day_at(ms, &tz).or_else(|| day_at(ms, &TimeZone::default())),
        };

        let mut acc = AccountToday::default();

        for ws in initial.workspaces {
            if ws.role == WorkspaceRole::Guest {
                continue;
            }
            if ws.sso_required || ws.password_required {
                acc.locked_workspace_count = acc.locked_workspace_count.saturating_add(1);
                continue;
            }
            let Some(entered) = self.enter_workspace_quietly(session.into(), &ws.id).await? else {
                acc.locked_workspace_count = acc.locked_workspace_count.saturating_add(1);
                continue;
            };
            let is_personal = ws.kind == OrgKind::Personal;
            let meta = TodayWorkspaceMeta {
                workspace_id: ws.id.clone(),
                workspace_name: if is_personal { String::new() } else { ws.name },
                org_id: ws.org_id,
                org_name: if is_personal {
                    String::new()
                } else {
                    ws.org_name
                },
                is_personal,
            };
            let kinds = entered.app.allowed_kinds();
            let (part, goals, more_goals) = entered
                .app
                .store()
                .workspace_today_with_goals(&ws.id, meta, user_id, &window, kinds)
                .await?;
            acc.due_goal_checkins.extend(goals);
            acc.has_more_due_goal_checkins |= more_goals;
            extend_account_today(&mut acc, part);
        }

        Ok(finish_account_today(acc, today_str))
    }
}

fn extend_account_today(acc: &mut AccountToday, part: WorkspaceToday) {
    acc.has_more_cards |= part.has_more_cards;
    acc.cards.extend(part.cards);
    acc.has_more_units |= part.has_more_units;
    acc.units.extend(part.units);
    acc.has_more_reviews |= part.has_more_reviews;
    acc.reviews.extend(part.reviews);
    acc.has_more_meetings |= part.has_more_meetings;
    acc.meetings.extend(part.meetings);
    acc.has_more_trips |= part.has_more_trips;
    acc.trips.extend(part.trips);
}

fn finish_account_today(mut acc: AccountToday, today: String) -> AccountToday {
    acc.today = today;
    sort_and_cap(&mut acc.cards, &mut acc.has_more_cards, |a, b| {
        a.due_date
            .cmp(&b.due_date)
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
    sort_and_cap(&mut acc.units, &mut acc.has_more_units, |a, b| {
        a.unit
            .scheduled_date
            .cmp(&b.unit.scheduled_date)
            .then_with(|| a.unit.unit_id.cmp(&b.unit.unit_id))
    });
    sort_and_cap(&mut acc.reviews, &mut acc.has_more_reviews, |a, b| {
        a.review
            .scheduled_date
            .cmp(&b.review.scheduled_date)
            .then_with(|| a.review.id.cmp(&b.review.id))
    });
    sort_and_cap(&mut acc.meetings, &mut acc.has_more_meetings, |a, b| {
        a.starts_at
            .cmp(&b.starts_at)
            .then_with(|| a.meeting_id.cmp(&b.meeting_id))
    });
    sort_and_cap(&mut acc.trips, &mut acc.has_more_trips, |a, b| {
        a.start_date
            .cmp(&b.start_date)
            .then_with(|| a.container_id.cmp(&b.container_id))
    });
    // Never checked in first, then the longest ago.
    sort_and_cap(
        &mut acc.due_goal_checkins,
        &mut acc.has_more_due_goal_checkins,
        |a, b| {
            a.last_checkin_at
                .cmp(&b.last_checkin_at)
                .then_with(|| a.goal_id.cmp(&b.goal_id))
        },
    );
    acc
}

fn sort_and_cap<T>(
    items: &mut Vec<T>,
    has_more: &mut bool,
    cmp: impl FnMut(&T, &T) -> std::cmp::Ordering,
) {
    items.sort_by(cmp);
    if items.len() > TODAY_SECTION_LIMIT {
        *has_more = true;
        items.truncate(TODAY_SECTION_LIMIT);
    }
}
