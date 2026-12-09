//! Workspace objectives (`goals`), their key results and weekly traffic-light check-ins.
//!
//! A goal is the workspace's: every member who is no guest reads and works on it. A key
//! result is measured by hand or read live from a board or from the goal owner's time
//! entries; a reader who cannot read that source is shown the value its last reader
//! synced, never the live one ([`KeyResultView::source_readable`]).

mod key_result_requests;
mod progress;
mod requests;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use self::key_result_requests::{
    CreateKeyResult, KeyResultChange, NewKeyResult, PatchKeyResult,
};
pub use self::progress::{goal_percent, key_result_percent};
pub use self::requests::{
    CreateGoal, CreateGoalCheckin, GOAL_SORT_ORDER_MAX, GoalChange, NewGoal, NewGoalCheckin,
    PatchGoal, parse_goal_date,
};
use crate::TodayWorkspaceMeta;

/// The goals of a workspace that are not archived, at most.
pub const GOALS_PER_WORKSPACE: usize = 200;
/// The goals of a workspace kept, archived ones too, at most.
pub const GOALS_KEPT_PER_WORKSPACE: usize = 1_000;
/// The check-ins one goal keeps, at most: twenty years of weeks.
pub const CHECKINS_PER_GOAL: usize = 1_040;
/// The key results of one goal, at most.
pub const KEY_RESULTS_PER_GOAL: usize = 20;
/// The characters of a goal's or a key result's title, at most.
pub const GOAL_TITLE_MAX_CHARS: usize = 200;
/// The characters of a goal's description, at most.
pub const GOAL_DESCRIPTION_MAX_CHARS: usize = 4_000;
/// The characters of a goal's period label (`2026 Q4`), at most.
pub const GOAL_PERIOD_MAX_CHARS: usize = 40;
/// The characters of a key result's unit (`건`, `h`, `%`), at most.
pub const KEY_RESULT_UNIT_MAX_CHARS: usize = 24;
/// The characters of each of the three lines of a check-in, at most.
pub const CHECKIN_NOTE_MAX_CHARS: usize = 2_000;
/// The magnitude a key result's start, current or target value stays within.
pub const KEY_RESULT_VALUE_LIMIT: f64 = 1e12;
/// The largest weight of a key result in its goal's progress.
pub const KEY_RESULT_WEIGHT_MAX: f64 = 100.0;
/// The days after its last check-in when a goal under way asks for its next; one never
/// checked in asks at once.
pub const CHECKIN_DUE_AFTER_DAYS: i64 = 7;
/// Milliseconds in a day.
const DAY_MILLIS: i64 = 86_400_000;
/// The check-ins of one page of a goal's history, at most.
pub const CHECKIN_PAGE_MAX: u32 = 50;
/// The check-ins of a page of a goal's history when the request names no limit.
pub const CHECKIN_PAGE_DEFAULT: u32 = 20;
/// The points of progress a goal's detail carries for its sparkline, the latest.
pub const GOAL_HISTORY_POINTS: usize = 26;
/// The characters of a search of the goals, at most.
pub const GOAL_SEARCH_MAX_CHARS: usize = 200;

/// Where a goal stands: three lights for a goal under way, and two ends.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// On track (`순항`).
    #[default]
    OnTrack,
    /// At risk (`주의`).
    AtRisk,
    /// Off track (`지연`).
    OffTrack,
    /// Achieved (`달성`).
    Achieved,
    /// Dropped: no longer pursued.
    Dropped,
}

/// A word that names no status of a goal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no goal status is called {0:?}")]
pub struct ParseGoalStatusError(String);

words!(
    GoalStatus,
    ParseGoalStatusError,
    OnTrack => "on_track",
    AtRisk => "at_risk",
    OffTrack => "off_track",
    Achieved => "achieved",
    Dropped => "dropped",
);

impl GoalStatus {
    /// Whether the goal is still pursued, and so asks for weekly check-ins.
    #[must_use]
    pub const fn is_under_way(self) -> bool {
        matches!(self, Self::OnTrack | Self::AtRisk | Self::OffTrack)
    }
}

/// The light a check-in gives its goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckinStatus {
    /// On track (`순항`).
    OnTrack,
    /// At risk (`주의`).
    AtRisk,
    /// Off track (`지연`).
    OffTrack,
    /// Achieved (`달성`).
    Achieved,
}

/// A word that names no light of a check-in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no check-in status is called {0:?}")]
pub struct ParseCheckinStatusError(String);

words!(
    CheckinStatus,
    ParseCheckinStatusError,
    OnTrack => "on_track",
    AtRisk => "at_risk",
    OffTrack => "off_track",
    Achieved => "achieved",
);

impl From<CheckinStatus> for GoalStatus {
    fn from(status: CheckinStatus) -> Self {
        match status {
            CheckinStatus::OnTrack => Self::OnTrack,
            CheckinStatus::AtRisk => Self::AtRisk,
            CheckinStatus::OffTrack => Self::OffTrack,
            CheckinStatus::Achieved => Self::Achieved,
        }
    }
}

/// Where a key result's current value comes from.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum KeyResultSource {
    /// Set by hand.
    #[default]
    Manual,
    /// The cards of a board that are done.
    BoardCardsDone,
    /// The cards of a board that are done, as a percentage of all of them.
    BoardCardsPercent,
    /// The hours of the goal owner's finished time entries between the goal's start and
    /// due dates (UTC days), on one board or the whole workspace.
    TimeHours,
}

/// A word that names no source of a key result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no key result source is called {0:?}")]
pub struct ParseKeyResultSourceError(String);

words!(
    KeyResultSource,
    ParseKeyResultSourceError,
    Manual => "manual",
    BoardCardsDone => "board_cards_done",
    BoardCardsPercent => "board_cards_percent",
    TimeHours => "time_hours",
);

impl KeyResultSource {
    /// Whether the source is a board, which must be named.
    #[must_use]
    pub const fn needs_board(self) -> bool {
        matches!(self, Self::BoardCardsDone | Self::BoardCardsPercent)
    }

    /// Whether the value is read from somewhere rather than set by hand.
    #[must_use]
    pub const fn is_live(self) -> bool {
        !matches!(self, Self::Manual)
    }
}

/// A goal as it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    /// Its identifier.
    pub id: String,
    /// The workspace it is of.
    pub workspace_id: String,
    /// The goal it is aligned under (a year's under which a quarter's sits).
    pub parent_goal_id: Option<String>,
    /// Who answers for it.
    pub owner_user_id: String,
    /// Who made it.
    pub created_by: String,
    /// Its title.
    pub title: String,
    /// What it is about.
    pub description: String,
    /// The period it is of, as its writers name it (`2026 Q4`, `2026-2학기`).
    pub period_label: String,
    /// The first day it counts from (`YYYY-MM-DD`).
    pub start_date: Option<String>,
    /// The day it is due (`YYYY-MM-DD`).
    pub due_date: Option<String>,
    /// Where it stands.
    pub status: GoalStatus,
    /// Its place among the goals of the workspace, smallest first.
    pub sort_order: i64,
    /// When it was archived, in ms; `null` while it is not.
    pub archived_at: Option<i64>,
    /// When it was made, in ms.
    pub created_at: i64,
    /// When it last changed, in ms.
    pub updated_at: i64,
}

impl Goal {
    /// Whether the goal asks for a check-in at `now`: it is under way, not archived, and
    /// had none (its latest at `last_checkin_at`) in the last [`CHECKIN_DUE_AFTER_DAYS`].
    /// The one rule the list of goals and Today both follow.
    #[must_use]
    pub fn needs_checkin(&self, last_checkin_at: Option<i64>, now: i64) -> bool {
        let since = now.saturating_sub(CHECKIN_DUE_AFTER_DAYS.saturating_mul(DAY_MILLIS));
        self.archived_at.is_none()
            && self.status.is_under_way()
            && last_checkin_at.is_none_or(|at| at <= since)
    }
}

/// The instant the calendar day `day` (`YYYY-MM-DD`) starts in UTC, in ms; `None` for
/// text that is no such day.
#[must_use]
pub fn utc_day_start(day: &str) -> Option<i64> {
    let Ok(date) = jiff::civil::Date::strptime("%Y-%m-%d", day) else {
        return None;
    };
    let Ok(start) = jiff::tz::TimeZone::UTC.to_timestamp(date.at(0, 0, 0, 0)) else {
        return None;
    };
    Some(start.as_millisecond())
}

/// A key result as it is stored.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyResult {
    /// Its identifier.
    pub id: String,
    /// The goal it measures.
    pub goal_id: String,
    /// Its title.
    pub title: String,
    /// The unit of its values.
    pub unit: String,
    /// Where it started.
    pub start_value: f64,
    /// The value last set by hand or synced from its source.
    pub current_value: f64,
    /// Where it is to get to.
    pub target_value: f64,
    /// Its weight in the goal's progress.
    pub weight: f64,
    /// Where its value comes from.
    pub source: KeyResultSource,
    /// The board it reads; `None` for a manual one, a workspace's hours, or a board gone.
    pub source_container_id: Option<String>,
    /// Whether it reads the whole workspace's hours, as chosen: never a board gone.
    pub whole_workspace: bool,
    /// When `current_value` was last read from the source, in ms.
    pub synced_at: Option<i64>,
    /// Its place among the key results of its goal.
    pub sort_order: i64,
    /// When it was made, in ms.
    pub created_at: i64,
    /// When it last changed, in ms.
    pub updated_at: i64,
}

/// A key result as one reader is shown it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KeyResultView {
    /// Its identifier.
    pub id: String,
    /// The goal it measures.
    pub goal_id: String,
    /// Its title.
    pub title: String,
    /// The unit of its values.
    pub unit: String,
    /// Where it started.
    pub start_value: f64,
    /// Its value: read live from its source when `live`, else the last set or synced.
    pub current_value: f64,
    /// Where it is to get to.
    pub target_value: f64,
    /// Its weight in the goal's progress.
    pub weight: f64,
    /// Where its value comes from.
    pub source_kind: KeyResultSource,
    /// The board it reads, for a reader who reads that board; else `null`.
    pub source_container_id: Option<String>,
    /// The title of that board, for a reader who reads it; else `null`.
    pub source_title: Option<String>,
    /// Whether this reader may read the source: `false` hides a board that is private
    /// to them, or gone, and another member's time; a manual key result is readable.
    pub source_readable: bool,
    /// Whether `currentValue` was read from the source for this answer.
    pub live: bool,
    /// When the stored value was last read from the source, in ms.
    pub synced_at: Option<i64>,
    /// How far it has come from its start to its target, `0..=100`.
    pub progress_percent: f64,
    /// Its place among the key results of its goal.
    pub sort_order: i64,
    /// When it was made, in ms.
    pub created_at: i64,
    /// When it last changed, in ms.
    pub updated_at: i64,
}

/// A weekly check-in of a goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalCheckin {
    /// Its identifier.
    pub id: String,
    /// The goal it is of.
    pub goal_id: String,
    /// Who posted it.
    pub author_id: String,
    /// The light it gave the goal.
    pub status: CheckinStatus,
    /// The goal's progress when it was posted, as its poster could read it, `0..=100`.
    pub progress_percent: u8,
    /// What moved this week (`이번 주 진척`).
    pub progress_note: String,
    /// What is in the way (`막힌 점`).
    pub blockers_note: String,
    /// What next week is about (`다음 주 집중`).
    pub next_focus_note: String,
    /// When it was posted, in ms.
    pub created_at: i64,
}

/// A goal with its key results, its progress and its latest check-in, as one reader is
/// shown it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalView {
    /// The goal.
    pub goal: Goal,
    /// The weighted progress of its key results, `0..=100`, from live values where this
    /// reader reads the source; without key results, that of its latest check-in.
    pub progress_percent: u8,
    /// Its key results, in their order.
    pub key_results: Vec<KeyResultView>,
    /// Its latest check-in.
    pub latest_checkin: Option<GoalCheckin>,
    /// Whether it is under way, not archived, and has had no check-in in the last
    /// seven days.
    pub needs_checkin: bool,
}

/// The goals of a workspace, as `listGoals` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalList {
    /// The goals asked for, by `sortOrder` then creation.
    pub goals: Vec<GoalView>,
    /// The period labels of the workspace's goals that are not archived, in order.
    pub periods: Vec<String>,
    /// The goals of the workspace that are not archived, against [`GOALS_PER_WORKSPACE`].
    pub active_count: u32,
    /// [`GOALS_PER_WORKSPACE`].
    pub active_limit: u32,
}

/// One point of a goal's progress over time: a check-in's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalProgressPoint {
    /// When it was posted, in ms.
    pub posted_at: i64,
    /// The progress it recorded, `0..=100`.
    pub progress_percent: u8,
    /// The light it gave.
    pub status: CheckinStatus,
}

/// One goal with the history of its progress, as `getGoal` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalDetail {
    /// The goal as the reader is shown it.
    pub view: GoalView,
    /// The goals aligned under it, by `sortOrder` then creation.
    pub child_goal_ids: Vec<String>,
    /// Its latest check-ins' progress, oldest first (at most [`GOAL_HISTORY_POINTS`]).
    pub history: Vec<GoalProgressPoint>,
}

/// A page of a goal's check-ins, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GoalCheckinPage {
    /// The check-ins of the page, newest first (`createdAt` then identifier, descending).
    pub checkins: Vec<GoalCheckin>,
    /// The cursor of the next page; `null` after the last.
    pub next_cursor: Option<String>,
}

/// What posting a check-in made: the check-in and the goal after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PostedGoalCheckin {
    /// The check-in.
    pub checkin: GoalCheckin,
    /// The goal, with its new status and its key results synced where the poster reads
    /// their source.
    pub goal: GoalView,
}

/// An active goal of the caller's that asks for this week's check-in, on Today.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodayGoalCheckin {
    /// The goal's identifier.
    pub goal_id: String,
    /// Its title.
    pub title: String,
    /// Its period label.
    pub period_label: String,
    /// Where it stands.
    pub status: GoalStatus,
    /// When it was last checked in, in ms; `null` if never.
    pub last_checkin_at: Option<i64>,
    /// The workspace it is of.
    pub workspace: TodayWorkspaceMeta,
}

/// What a listing of the goals of a workspace asks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoalFilter {
    /// Only the goals of this period label.
    pub period: Option<String>,
    /// Only the goals in this status.
    pub status: Option<GoalStatus>,
    /// Archived goals too.
    pub include_archived: bool,
    /// Words each of which is in the title, the description or the period label.
    pub words: Vec<String>,
}

/// The place after which a page of check-ins starts: the last check-in of the page
/// before, as `<createdAt>_<id>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckinCursor {
    /// When that check-in was posted, in ms.
    pub created_at: i64,
    /// Its identifier.
    pub id: String,
}

impl CheckinCursor {
    /// The cursor of `checkin`, as the next page asks for it.
    #[must_use]
    pub fn after(checkin: &GoalCheckin) -> String {
        format!("{}_{}", checkin.created_at, checkin.id)
    }
}

impl std::str::FromStr for CheckinCursor {
    type Err = ParseCheckinCursorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let refused = || ParseCheckinCursorError(text.to_owned());
        let (at, id) = text.split_once('_').ok_or_else(refused)?;
        let created_at = at.parse::<i64>().map_err(|_| refused())?;
        if !crate::is_id(id) {
            return Err(refused());
        }
        Ok(Self {
            created_at,
            id: id.to_owned(),
        })
    }
}

/// A cursor of check-ins that no page gave.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no cursor of check-ins")]
pub struct ParseCheckinCursorError(String);
