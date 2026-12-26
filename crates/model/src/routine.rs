//! Daily routines of a workspace: habits checked off (`check`) and quantities logged
//! (`metric`) toward a target, on so many days of each ISO week (Monday to Sunday).
//!
//! A routine is the workspace's: in a shared workspace every member who is no guest sees
//! it and logs their own days, and the team sees who checked in; in a user's own space it
//! is the owner's alone. A member's log of a day (`YYYY-MM-DD` in their time zone) holds a
//! value and a short note; teammates see values, never notes.
//!
//! No AI assistant, webhook, search index, public link or broadcast reads a routine. An
//! agent with a member's personal API token does, as that member: the MCP tool
//! `list_routines` gives the routines with the member's own days and notes, and
//! `log_routine` writes one of those days.

mod assemble;
mod requests;
mod streak;
#[cfg(test)]
mod tests;
mod views;

use serde::{Deserialize, Serialize};

pub use assemble::{routine_participants, routine_views, today_routine};
pub use requests::{
    CreateRoutine, NewRoutine, PatchRoutine, PutRoutineLog, RoutineChange, RoutineLogWrite,
    check_log_date, check_range,
};
pub use streak::{WeeklyStreak, is_done, monday_of, weekly_streak};
pub use views::{
    RoutineList, RoutineLog, RoutineParticipant, RoutineParticipants, RoutineTeam, RoutineTeamDay,
    RoutineView, TodayRoutine, TodayRoutines,
};

/// The most routines a workspace has that are not archived.
pub const ROUTINES_MAX_ACTIVE: u64 = 100;
/// The most routines a workspace has, archived ones included.
pub const ROUTINES_MAX_TOTAL: u64 = 500;
/// The longest title of a routine, in characters.
pub const ROUTINE_TITLE_MAX_CHARS: usize = 80;
/// The longest icon of a routine (an emoji, or a short token), in characters.
pub const ROUTINE_ICON_MAX_CHARS: usize = 16;
/// The longest unit of a metric (`분`, `km`, `시간`), in characters.
pub const ROUTINE_UNIT_MAX_CHARS: usize = 24;
/// The longest note of a day, in characters.
pub const ROUTINE_NOTE_MAX_CHARS: usize = 280;
/// The largest value a day or a target may hold.
pub const ROUTINE_VALUE_MAX: f64 = 1_000_000.0;
/// How many days a member may write: today and the 13 days before it.
pub const ROUTINE_BACKFILL_DAYS: i64 = 14;
/// The most days a list of logs covers (53 weeks).
pub const ROUTINE_RANGE_MAX_DAYS: i64 = 371;
/// How many weeks back a streak is counted, the week of today included.
pub const ROUTINE_STREAK_WEEKS: i64 = 106;
/// How many days a team's rows cover, today included.
pub const ROUTINE_TEAM_DAYS: i64 = 30;
/// The most participants a team view lists, the most recently active first.
pub const ROUTINE_PARTICIPANTS_MAX: i64 = 200;

/// What a routine counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RoutineKind {
    /// A habit: a day is done when it is checked off (value `1`).
    Check,
    /// A quantity: a day is done when its value reaches the target.
    Metric,
}

/// A word of the database or of a request that names no [`RoutineKind`] or
/// [`RoutineColor`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no routine kind or color is called {0:?}")]
pub struct UnknownRoutineWord(pub String);

words!(RoutineKind, UnknownRoutineWord, Check => "check", Metric => "metric");

/// The color of a routine: the key of a semantic token of the web's palette.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RoutineColor {
    /// Grass green, the default.
    #[default]
    Green,
    /// Teal.
    Teal,
    /// Blue.
    Blue,
    /// Violet.
    Violet,
    /// Rose.
    Rose,
    /// Amber.
    Amber,
    /// Slate.
    Slate,
}

words!(
    RoutineColor,
    UnknownRoutineWord,
    Green => "green",
    Teal => "teal",
    Blue => "blue",
    Violet => "violet",
    Rose => "rose",
    Amber => "amber",
    Slate => "slate",
);

/// Which routines of a workspace a reader may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineEditing {
    /// Those they made: a member of a shared workspace who is no admin of it.
    Own,
    /// Every one: an admin of the workspace, or the owner of the space.
    Any,
}

impl RoutineEditing {
    /// Whether `user_id`, who may change routines so, may change `routine`.
    #[must_use]
    pub fn allows(self, routine: &Routine, user_id: &str) -> bool {
        self == Self::Any || routine.created_by.as_deref() == Some(user_id)
    }
}

/// The outcome of changing or removing a routine under the workspace's row lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineWrite<T> {
    /// The write succeeded.
    Applied(T),
    /// The caller was neither the routine's maker, a workspace admin, nor the space's
    /// owner when the write ran.
    Forbidden,
}

/// A routine as the store keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    /// Its identifier.
    pub id: String,
    /// The workspace it is in.
    pub workspace_id: String,
    /// Who made it; none once that account is gone.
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
    /// The value that makes a day done (`1` for a habit).
    pub target_value: f64,
    /// On how many days of a week it is to be done (`1..=7`).
    pub target_days_per_week: u8,
    /// Where it stands among the workspace's routines, smallest first.
    pub sort_order: i32,
    /// When it was archived, if it was.
    pub archived_at: Option<i64>,
    /// When it was made.
    pub created_at: i64,
    /// When it last changed.
    pub updated_at: i64,
}

/// What a day of a routine holds for one member, as the store reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineDay {
    /// The routine.
    pub routine_id: String,
    /// The member, when the read spans members.
    pub user_id: String,
    /// The day, `YYYY-MM-DD`.
    pub date: String,
    /// The value.
    pub value: f64,
    /// The note; empty where the reader may not see it.
    pub note: String,
}

/// How many days of one ISO week a member did a routine, as the store counts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineWeek {
    /// The routine.
    pub routine_id: String,
    /// The Monday of the week, `YYYY-MM-DD`.
    pub monday: String,
    /// The days of the week that were done.
    pub done_days: u8,
}

/// The days a read of a workspace's routines spans for one member, `YYYY-MM-DD` each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineWindow {
    /// Today in the member's time zone: its day is read whatever the range.
    pub today: String,
    /// The first day of the logs read.
    pub from: String,
    /// The last day of the logs read.
    pub to: String,
    /// The Monday of the oldest week a streak counts.
    pub streak_since: String,
    /// The first day a team's counts read, for a shared workspace; none for one's own.
    pub team_since: Option<String>,
    /// Whether archived routines are left out.
    pub active_only: bool,
    /// The one routine read, when not all of them are.
    pub only: Option<String>,
}

/// What a read of a workspace's routines finds for one member.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutineReads {
    /// The routines.
    pub routines: Vec<Routine>,
    /// The member's days of the routines not archived, in the range and today.
    pub days: Vec<RoutineDay>,
    /// The member's done days by week since the window's first streak week.
    pub weeks: Vec<RoutineWeek>,
    /// The team's counts, for a shared workspace.
    pub team: Vec<RoutineTeamCount>,
}

/// How a shared workspace's members did a routine lately, as the store counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineTeamCount {
    /// The routine.
    pub routine_id: String,
    /// Members who logged it in the last [`ROUTINE_TEAM_DAYS`] days.
    pub participants: u32,
    /// Members whose today is done.
    pub checked_in_today: u32,
}
