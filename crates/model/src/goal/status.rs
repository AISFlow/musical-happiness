//! Where a goal stands, the light a check-in gives it, and where a key result's value
//! comes from: each a word the store and the API spell alike.

use serde::{Deserialize, Serialize};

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
