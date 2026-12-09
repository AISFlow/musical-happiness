//! What the server answers about routines.

use serde::{Deserialize, Serialize};

use super::{Routine, RoutineColor, RoutineKind, WeeklyStreak};

/// One day of a routine of the reader's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineLog {
    /// The day, `YYYY-MM-DD` in the reader's time zone.
    pub date: String,
    /// The value: `1` for a habit checked off, the quantity of a metric.
    pub value: f64,
    /// The reader's note of the day, or empty.
    pub note: String,
}

/// How a shared workspace's members do a routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineTeam {
    /// Members who logged it in the last 30 days.
    pub participants: u32,
    /// Members whose today is done.
    pub checked_in_today: u32,
}

/// A routine as its workspace's members read it, with the reader's days and streak.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineView {
    /// Its identifier.
    pub id: String,
    /// The workspace it is in.
    pub workspace_id: String,
    /// Who made it; left out once that account is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Its title.
    pub title: String,
    /// Its icon, or empty.
    pub icon: String,
    /// Its color.
    pub color: RoutineColor,
    /// What it counts.
    pub kind: RoutineKind,
    /// The unit of a metric, or empty.
    pub unit: String,
    /// The value that makes a day done.
    pub target_value: f64,
    /// On how many days of a week it is to be done.
    pub target_days_per_week: u8,
    /// Its place among the workspace's routines.
    pub sort_order: i32,
    /// When it was archived; left out while it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<i64>,
    /// When it was made.
    pub created_at: i64,
    /// When it last changed.
    pub updated_at: i64,
    /// Whether the reader may change it: its maker, a workspace admin, or the owner of
    /// the space.
    pub can_edit: bool,
    /// The reader's days of it in the range asked for, oldest first; none for one that
    /// is archived.
    pub logs: Vec<RoutineLog>,
    /// The reader's day of it today; left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_log: Option<RoutineLog>,
    /// ISO weeks in a row the reader met its target, this week counted once met.
    pub current_weekly_streak: u32,
    /// The reader's longest run of weeks met in the last two years.
    pub best_weekly_streak: u32,
    /// The days of this week the reader did it.
    pub this_week_done: u8,
    /// How the team does it; in a shared workspace alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<RoutineTeam>,
}

impl RoutineView {
    /// The view of `routine` for a reader with `streak` and `logs`, who may not change it
    /// (`can_edit`), has no day of it today and reads no team.
    #[must_use]
    pub fn new(routine: Routine, streak: WeeklyStreak, logs: Vec<RoutineLog>) -> Self {
        Self {
            id: routine.id,
            workspace_id: routine.workspace_id,
            created_by: routine.created_by,
            title: routine.title,
            icon: routine.icon,
            color: routine.color,
            kind: routine.kind,
            unit: routine.unit,
            target_value: routine.target_value,
            target_days_per_week: routine.target_days_per_week,
            sort_order: routine.sort_order,
            archived_at: routine.archived_at,
            created_at: routine.created_at,
            updated_at: routine.updated_at,
            can_edit: false,
            logs,
            today_log: None,
            current_weekly_streak: streak.current,
            best_weekly_streak: streak.best,
            this_week_done: streak.this_week_done,
            team: None,
        }
    }
}

/// The routines of a workspace, with the reader's days.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineList {
    /// Today in the reader's time zone, `YYYY-MM-DD`: the day a client writes as today.
    pub today: String,
    /// The Monday of this ISO week.
    pub week_start: String,
    /// The first day of `logs`.
    pub from: String,
    /// The last day of `logs`.
    pub to: String,
    /// Whether the workspace is shared, and its routines have a team.
    pub shared: bool,
    /// The routines: those not archived first, by `sortOrder`, then the archived.
    pub routines: Vec<RoutineView>,
}

/// A routine on the reader's Today.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodayRoutine {
    /// Its identifier.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Its icon, or empty.
    pub icon: String,
    /// Its color.
    pub color: RoutineColor,
    /// What it counts.
    pub kind: RoutineKind,
    /// The unit of a metric, or empty.
    pub unit: String,
    /// The value that makes a day done.
    pub target_value: f64,
    /// On how many days of a week it is to be done.
    pub target_days_per_week: u8,
    /// The reader's value today, 0 for none.
    pub today_value: f64,
    /// The days of this week the reader did it.
    pub this_week_done: u8,
    /// ISO weeks in a row the reader met its target.
    pub current_weekly_streak: u32,
}

/// The routines of a workspace that are not archived, as the reader's Today shows them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodayRoutines {
    /// Today in the reader's time zone, `YYYY-MM-DD`.
    pub today: String,
    /// The routines, by `sortOrder`.
    pub routines: Vec<TodayRoutine>,
}

/// A value of one day on a team's row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineTeamDay {
    /// The day, `YYYY-MM-DD`.
    pub date: String,
    /// The member's value that day.
    pub value: f64,
}

/// One member of a shared workspace who does a routine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineParticipant {
    /// The member.
    pub user_id: String,
    /// The days of this week they did it.
    pub this_week_done: u8,
    /// Whether their today is done.
    pub checked_in_today: bool,
    /// Their days of the last 30 with a value, oldest first; no notes.
    pub days: Vec<RoutineTeamDay>,
}

/// Who of a shared workspace does a routine lately.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoutineParticipants {
    /// Today in the reader's time zone, `YYYY-MM-DD`.
    pub today: String,
    /// The first day of the rows.
    pub from: String,
    /// The members who logged it in the last 30 days, the most recently active first,
    /// at most 200.
    pub participants: Vec<RoutineParticipant>,
}
