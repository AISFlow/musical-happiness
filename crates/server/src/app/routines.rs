//! The routines of a workspace: the reader's days and weekly streaks, the team's counts
//! in a shared workspace, the reader's Today, and the one-tap write of a day.
//!
//! Nothing here broadcasts, indexes, audits, notifies or posts a webhook: a routine and
//! its days stay on the server, in a shared workspace as in a user's own space.

use fvoci_model::routine::{
    PatchRoutine, PutRoutineLog, ROUTINE_STREAK_WEEKS, ROUTINE_TEAM_DAYS, Routine, RoutineEditing,
    RoutineList, RoutineParticipants, RoutineView, RoutineWindow, RoutineWrite, TodayRoutines,
    check_log_date, check_range, monday_of, routine_participants, routine_views, today_routine,
};
use fvoci_model::{OrgKind, WorkspaceRole, add_days};

use super::unit_reviews::day_in;
use super::{App, Device};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing as _};

/// The weeks of the heat map a list reads by default: this one and the 52 before it.
const HEATMAP_WEEKS_BEFORE: i64 = 52;

/// Who reads a workspace's routines, and what they are there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RoutineReader<'a> {
    /// The workspace.
    pub(crate) workspace_id: &'a str,
    /// The reader.
    pub(crate) user_id: &'a str,
    /// What they are in the workspace.
    pub(crate) role: WorkspaceRole,
    /// What the workspace's organization is.
    pub(crate) kind: OrgKind,
}

impl RoutineReader<'_> {
    /// Which routines of the workspace the reader may change: any, as an admin of it or
    /// the owner of the space, and otherwise those they made.
    fn editing(&self) -> RoutineEditing {
        if self.kind == OrgKind::Personal || self.role == WorkspaceRole::Admin {
            RoutineEditing::Any
        } else {
            RoutineEditing::Own
        }
    }

    fn may_edit(&self, routine: &Routine) -> bool {
        self.editing().allows(routine, self.user_id)
    }
}

/// Which routines of a workspace a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoutinesListed {
    /// Those that are not archived.
    Active,
    /// All of them.
    WithArchived,
}

/// What a request names the day of a log by, for the refusal of one to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogDateIn {
    /// `logDate` of the path of a route.
    Path,
    /// `date` among the arguments of a tool.
    Arguments,
}

impl LogDateIn {
    /// The refusal of a day that is not one of the last 14.
    fn refused(self) -> AppError {
        let refused = |name: &str| {
            AppError::bad_request(format_args!(
                "{name} is a day from 13 days before today to today"
            ))
        };
        match self {
            Self::Path => refused("logDate").with_parameter("logDate"),
            Self::Arguments => refused("date").with_field("date"),
        }
    }
}

fn days_before(day: &str, days: i64) -> Result<String, AppError> {
    add_days(day, -days).ok_or_else(|| AppError::internal("a day is outside supported years"))
}

/// The window of a read on `today`, from `from` to `to`.
fn window(
    today: String,
    from: String,
    to: String,
    reader: &RoutineReader<'_>,
    only: Option<&str>,
) -> Result<RoutineWindow, AppError> {
    let monday = monday_of(&today).ok_or_else(|| AppError::internal("today is no day"))?;
    let team_since = if reader.kind == OrgKind::Shared {
        Some(days_before(&today, ROUTINE_TEAM_DAYS - 1)?)
    } else {
        None
    };
    Ok(RoutineWindow {
        streak_since: days_before(&monday, 7 * (ROUTINE_STREAK_WEEKS - 1))?,
        today,
        from,
        to,
        team_since,
        active_only: false,
        only: only.map(str::to_owned),
    })
}

impl App {
    /// The day it is for `user_id`, as Today reads it for `device`.
    async fn routine_today(&self, user_id: &str, device: &Device) -> Result<String, AppError> {
        let zone = self.user_time_zone(user_id, device).await?;
        day_in(now_millis(), &zone)
    }

    /// The routines of the reader's workspace with their days from `range` (by default
    /// this ISO week and the 52 before it, to today), streaks and team counts.
    ///
    /// # Errors
    ///
    /// Returns 400 for a range that is not two days at most 371 days apart, and the
    /// store's error.
    pub(crate) async fn list_routines(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        range: Option<(String, String)>,
    ) -> Result<RoutineList, AppError> {
        let today = self.routine_today(reader.user_id, device).await?;
        let (from, to) = match range {
            Some((from, to)) if check_range(&from, &to) => (from, to),
            Some(_) => {
                return Err(AppError::bad_request(
                    "from and to are days, from not after to, at most 371 days apart",
                )
                .with_parameter("from"));
            }
            None => {
                let monday =
                    monday_of(&today).ok_or_else(|| AppError::internal("today is no day"))?;
                (
                    days_before(&monday, 7 * HEATMAP_WEEKS_BEFORE)?,
                    today.clone(),
                )
            }
        };
        let window = window(today, from, to, reader, None)?;
        self.routines_over(reader, window).await
    }

    /// The routines of the reader's workspace as [`App::list_routines`] reads them, with
    /// their last `days` days, of which today is one; those that `listed` names.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn latest_routines(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        days: u32,
        listed: RoutinesListed,
    ) -> Result<RoutineList, AppError> {
        let today = self.routine_today(reader.user_id, device).await?;
        let from = days_before(&today, i64::from(days) - 1)?;
        let mut window = window(today.clone(), from, today, reader, None)?;
        window.active_only = listed == RoutinesListed::Active;
        self.routines_over(reader, window).await
    }

    /// The routines of the reader's workspace over `window`.
    async fn routines_over(
        &self,
        reader: &RoutineReader<'_>,
        window: RoutineWindow,
    ) -> Result<RoutineList, AppError> {
        let week_start =
            monday_of(&window.today).ok_or_else(|| AppError::internal("today is no day"))?;
        let reads = self
            .store()
            .read_routines(reader.workspace_id, reader.user_id, &window)
            .await?;
        let routines = routine_views(reads, &window, reader.user_id, reader.editing());
        Ok(RoutineList {
            shared: window.team_since.is_some(),
            today: window.today,
            week_start,
            from: window.from,
            to: window.to,
            routines,
        })
    }

    /// One routine of the reader's workspace, without its days.
    ///
    /// # Errors
    ///
    /// Returns 404 for a routine the workspace has not, and the store's error.
    pub(crate) async fn routine(
        &self,
        reader: &RoutineReader<'_>,
        routine_id: &str,
    ) -> Result<Routine, AppError> {
        self.store()
            .routine(reader.workspace_id, routine_id)
            .await
            .or_missing("routine")
    }

    /// The routines of the reader's workspace that are not archived, as Today shows them.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn today_routines(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
    ) -> Result<TodayRoutines, AppError> {
        let today = self.routine_today(reader.user_id, device).await?;
        let mut window = window(today.clone(), today.clone(), today, reader, None)?;
        window.team_since = None;
        window.active_only = true;
        let reads = self
            .store()
            .read_routines(reader.workspace_id, reader.user_id, &window)
            .await?;
        let routines = routine_views(reads, &window, reader.user_id, reader.editing())
            .into_iter()
            .map(today_routine)
            .collect();
        Ok(TodayRoutines {
            today: window.today,
            routines,
        })
    }

    /// One routine of the reader's workspace as they read it, with their day `date`
    /// alone in `logs`.
    async fn routine_view(
        &self,
        reader: &RoutineReader<'_>,
        today: String,
        date: String,
        routine_id: &str,
    ) -> Result<RoutineView, AppError> {
        let window = window(today, date.clone(), date, reader, Some(routine_id))?;
        let reads = self
            .store()
            .read_routines(reader.workspace_id, reader.user_id, &window)
            .await?;
        routine_views(reads, &window, reader.user_id, reader.editing())
            .pop()
            .ok_or_else(|| AppError::not_found("routine"))
    }

    /// Makes a routine in the reader's workspace.
    ///
    /// # Errors
    ///
    /// Returns 400 for a body refused and past the workspace's caps, and the store's error.
    pub(crate) async fn create_routine(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        request: &fvoci_model::routine::CreateRoutine,
    ) -> Result<RoutineView, AppError> {
        let new = request.check_request()?;
        let routine = self
            .store()
            .create_routine(reader.workspace_id, reader.user_id, &new, now_millis())
            .await?;
        let today = self.routine_today(reader.user_id, device).await?;
        self.routine_view(reader, today.clone(), today, &routine.id)
            .await
    }

    /// Changes a routine of the reader's workspace: one they made, or any for an admin of
    /// the workspace or the owner of the space.
    ///
    /// # Errors
    ///
    /// Returns 404 for a routine the workspace has not, 403 for one the reader may not
    /// change, 400 for a body refused, and the store's error.
    pub(crate) async fn patch_routine(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        routine_id: &str,
        patch: &PatchRoutine,
    ) -> Result<RoutineView, AppError> {
        let routine = self
            .store()
            .routine(reader.workspace_id, routine_id)
            .await?;
        if !reader.may_edit(&routine) {
            return Err(AppError::forbidden(
                "a routine is changed by its maker or an admin of the workspace",
            ));
        }
        let change = patch.check_request(routine.kind)?;
        let written = self
            .store()
            .patch_routine(
                reader.workspace_id,
                reader.user_id,
                routine_id,
                &change,
                now_millis(),
            )
            .await?;
        if matches!(written, RoutineWrite::Forbidden) {
            return Err(AppError::forbidden(
                "a routine is changed by its maker or an admin of the workspace",
            ));
        }
        let today = self.routine_today(reader.user_id, device).await?;
        self.routine_view(reader, today.clone(), today, routine_id)
            .await
    }

    /// Takes a routine of the reader's workspace away, with everybody's days of it.
    ///
    /// # Errors
    ///
    /// As [`App::patch_routine`].
    pub(crate) async fn delete_routine(
        &self,
        reader: &RoutineReader<'_>,
        routine_id: &str,
    ) -> Result<(), AppError> {
        let written = self
            .store()
            .delete_routine(reader.workspace_id, reader.user_id, routine_id)
            .await?;
        if matches!(written, RoutineWrite::Forbidden) {
            return Err(AppError::forbidden(
                "a routine is taken away by its maker or an admin of the workspace",
            ));
        }
        Ok(())
    }

    /// Writes the reader's day `date` of a routine (none, or a value of 0, takes it
    /// away), and answers the routine with that day and the streak as they are now.
    ///
    /// # Errors
    ///
    /// Returns 404 for a routine the workspace has not or that is archived, 400 for a
    /// body refused or a day that is not one of the last 14 in the reader's time zone,
    /// and the store's error.
    pub(crate) async fn put_routine_day(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        (routine_id, date, named): (&str, &str, LogDateIn),
        body: Option<&PutRoutineLog>,
    ) -> Result<RoutineView, AppError> {
        let routine = self
            .store()
            .routine(reader.workspace_id, routine_id)
            .await?;
        let write = match body {
            Some(body) => body.check_request(routine.kind)?,
            None => None,
        };
        let today = self.routine_today(reader.user_id, device).await?;
        if !check_log_date(date, &today) {
            return Err(named.refused());
        }
        self.store()
            .put_routine_day(
                reader.workspace_id,
                reader.user_id,
                routine_id,
                date,
                write.as_ref(),
                now_millis(),
            )
            .await?;
        self.routine_view(reader, today, date.to_owned(), routine_id)
            .await
    }

    /// Who of the reader's shared workspace did a routine in the last 30 days, with
    /// their values (no notes).
    ///
    /// # Errors
    ///
    /// Returns 404 for a routine the workspace has not or that is archived, and the
    /// store's error.
    pub(crate) async fn routine_participants(
        &self,
        reader: &RoutineReader<'_>,
        device: &Device,
        routine_id: &str,
    ) -> Result<RoutineParticipants, AppError> {
        let today = self.routine_today(reader.user_id, device).await?;
        let from = days_before(&today, ROUTINE_TEAM_DAYS - 1)?;
        let (routine, days) = self
            .store()
            .routine_team_days(reader.workspace_id, routine_id, &from, &today)
            .await?;
        let participants = routine_participants(&routine, days, &today);
        Ok(RoutineParticipants {
            today,
            from,
            participants,
        })
    }
}
