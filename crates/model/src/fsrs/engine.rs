//! Pure-Rust deterministic FSRS-5 spaced-repetition scheduler (MIT/Apache-2.0 clean-room
//! implementation with zero third-party dependencies).
//!
//! Implements the open FSRS-5 memory model (power-law forgetting curve, difficulty mean
//! reversion, short-term same-day stability updates, and bounded interval scheduling).

mod formulas;

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use self::formulas::{
    elapsed_days_since, monotonic_intervals, next_difficulty_value, raw_candidate_stabilities,
    sanitize_difficulty, sanitize_stability, seconds_to_days_f64,
};

/// Milliseconds per second.
pub const MILLIS_PER_SECOND: i64 = 1_000;
/// Seconds per minute.
pub const SECONDS_PER_MINUTE: i64 = 60;
/// Seconds per hour.
pub const SECONDS_PER_HOUR: i64 = 3_600;
/// Seconds per day (24 hours).
pub const SECONDS_PER_DAY: i64 = 86_400;

/// Default target retention probability (`0.9` = 90% recall at due time).
pub const DEFAULT_DESIRED_RETENTION: f64 = 0.9;
/// Minimum allowed desired retention probability.
pub const MIN_DESIRED_RETENTION: f64 = 0.7;
/// Maximum allowed desired retention probability.
pub const MAX_DESIRED_RETENTION: f64 = 0.97;

/// Minimum stability floor in days.
pub const MIN_STABILITY_DAYS: f64 = 0.01;
/// Minimum difficulty bound (`1.0`).
pub const MIN_DIFFICULTY: f64 = 1.0;
/// Maximum difficulty bound (`10.0`).
pub const MAX_DIFFICULTY: f64 = 10.0;
/// Maximum scheduled interval in days (100 years).
pub const MAX_SCHEDULED_DAYS: f64 = 36_500.0;

/// Short-term retry interval for `Again` (10 minutes).
pub const AGAIN_STEP_SECONDS: i64 = 10 * SECONDS_PER_MINUTE;
/// Short-term step for `Hard` on a brand-new card (12 hours).
pub const NEW_HARD_STEP_SECONDS: i64 = 12 * SECONDS_PER_HOUR;

/// FSRS-5 power-law forgetting curve decay exponent.
const DECAY: f64 = -0.5;
/// FSRS-5 forgetting curve factor chosen so `R(S, S) = 0.9` (`0.9^(-2) - 1 = 19/81`).
const FACTOR: f64 = 19.0 / 81.0;

/// Standard FSRS-5 19-parameter default weight vector.
pub const FSRS5_DEFAULT_WEIGHTS: [f64; 19] = [
    0.402_55, 1.183_85, 3.173, 15.691_05, 7.194_9, 0.534_5, 1.460_4, 0.004_6, 1.545_75, 0.119_2,
    1.019_25, 1.939_5, 0.11, 0.296_05, 2.269_8, 0.231_5, 2.989_8, 0.516_55, 0.662_1,
];

/// Learning lifecycle state of an FSRS card.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum FsrsState {
    /// Never reviewed yet.
    #[default]
    New,
    /// Reviewed on initial acquisition (`Again` or short-term step).
    Learning,
    /// Graduated to long-term spaced repetition.
    Review,
    /// Lapsed from `Review` (`Again`) and currently relearning.
    Relearning,
}

impl FsrsState {
    /// Numeric database representation (`0..=3`).
    #[must_use]
    pub const fn code(self) -> i16 {
        match self {
            Self::New => 0,
            Self::Learning => 1,
            Self::Review => 2,
            Self::Relearning => 3,
        }
    }

    /// Decodes a numeric database state code (`0..=3`).
    ///
    /// # Errors
    ///
    /// Returns [`InvalidFsrsStateError`] for any value outside `0..=3`.
    pub const fn from_code(code: i16) -> Result<Self, InvalidFsrsStateError> {
        match code {
            0 => Ok(Self::New),
            1 => Ok(Self::Learning),
            2 => Ok(Self::Review),
            3 => Ok(Self::Relearning),
            other => Err(InvalidFsrsStateError(other)),
        }
    }
}

/// Error returned when decoding an unknown numeric FSRS state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid FSRS state code {0} (expected 0..=3)")]
pub struct InvalidFsrsStateError(pub i16);

/// Recall quality rating submitted by a learner (`1=Again`, `2=Hard`, `3=Good`, `4=Easy`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum FsrsRating {
    /// Complete lapse / failed recall (`1`).
    Again,
    /// Recalled with substantial difficulty (`2`).
    Hard,
    /// Recalled with normal effort (`3`).
    Good,
    /// Recalled effortlessly (`4`).
    Easy,
}

impl FsrsRating {
    /// All ratings in ascending order (`Again`, `Hard`, `Good`, `Easy`).
    pub const ALL: [Self; 4] = [Self::Again, Self::Hard, Self::Good, Self::Easy];

    /// Numeric rating (`1..=4`).
    #[must_use]
    pub const fn code(self) -> i16 {
        match self {
            Self::Again => 1,
            Self::Hard => 2,
            Self::Good => 3,
            Self::Easy => 4,
        }
    }

    /// Decodes a numeric rating (`1..=4`).
    ///
    /// # Errors
    ///
    /// Returns [`InvalidFsrsRatingError`] for any value outside `1..=4`.
    pub const fn from_code(code: i16) -> Result<Self, InvalidFsrsRatingError> {
        match code {
            1 => Ok(Self::Again),
            2 => Ok(Self::Hard),
            3 => Ok(Self::Good),
            4 => Ok(Self::Easy),
            other => Err(InvalidFsrsRatingError(other)),
        }
    }
}

impl fmt::Display for FsrsRating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Again => "again",
            Self::Hard => "hard",
            Self::Good => "good",
            Self::Easy => "easy",
        })
    }
}

/// Error returned when decoding an unknown numeric FSRS rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid FSRS rating code {0} (expected 1..=4)")]
pub struct InvalidFsrsRatingError(pub i16);

/// Mutable scheduling snapshot of one FSRS card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FsrsSnapshot {
    /// Current lifecycle state.
    pub state: FsrsState,
    /// Memory stability in days (`0` for unreviewed new cards).
    pub stability: f64,
    /// Difficulty on `[1.0, 10.0]` (`0` for unreviewed new cards).
    pub difficulty: f64,
    /// Elapsed days since the previous review.
    pub elapsed_days: f64,
    /// Scheduled interval in days for the current due date.
    pub scheduled_days: f64,
    /// Total review count.
    pub reps: i32,
    /// Total lapse count (`Again` while in `Review`).
    pub lapses: i32,
    /// Scheduled due timestamp in milliseconds since Unix epoch.
    pub due_at: i64,
    /// Timestamp of the last review in milliseconds since Unix epoch.
    pub last_review_at: Option<i64>,
}

/// Result of applying one FSRS rating at a given timestamp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FsrsOutcome {
    /// Updated scheduling snapshot to persist on the card.
    pub next: FsrsSnapshot,
    /// Scheduled delay from `now_ms` in whole seconds.
    pub interval_seconds: i64,
}

/// Next-interval preview for one rating choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsIntervalPreview {
    /// Delay until the next review in whole seconds.
    pub interval_seconds: i64,
    /// Resulting due timestamp in milliseconds since the Unix epoch.
    pub due_at: i64,
}

/// Backend-computed next-interval previews for all four ratings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FsrsIntervalPreviews {
    /// Preview if rated `Again` (`1`).
    pub again: FsrsIntervalPreview,
    /// Preview if rated `Hard` (`2`).
    pub hard: FsrsIntervalPreview,
    /// Preview if rated `Good` (`3`).
    pub good: FsrsIntervalPreview,
    /// Preview if rated `Easy` (`4`).
    pub easy: FsrsIntervalPreview,
}

/// Computes recall probability `R(t, S)` on the FSRS-5 power-law forgetting curve.
#[must_use]
pub fn retrievability(elapsed_days: f64, stability: f64) -> f64 {
    if !elapsed_days.is_finite() || !stability.is_finite() || stability <= 0.0 {
        return 0.0;
    }
    let t = elapsed_days.max(0.0);
    (1.0 + FACTOR * t / stability).powf(DECAY).clamp(0.0, 1.0)
}

/// Computes the FSRS-5 target interval in days for stability `s` and desired retention `r`.
#[must_use]
pub fn interval_days_for_retention(stability: f64, desired_retention: f64) -> f64 {
    let r = desired_retention.clamp(MIN_DESIRED_RETENTION, MAX_DESIRED_RETENTION);
    let s = stability.max(MIN_STABILITY_DAYS);
    let raw = (s / FACTOR) * (r.powf(1.0 / DECAY) - 1.0);
    if raw.is_finite() {
        raw.clamp(1.0, MAX_SCHEDULED_DAYS).round()
    } else {
        1.0
    }
}

/// Computes the deterministic next state and interval for `card` rated `rating` at `now_ms`.
#[must_use]
pub fn schedule_review(
    card: &FsrsSnapshot,
    rating: FsrsRating,
    now_ms: i64,
    desired_retention: f64,
) -> FsrsOutcome {
    let retention = desired_retention.clamp(MIN_DESIRED_RETENTION, MAX_DESIRED_RETENTION);
    let elapsed_days = elapsed_days_since(card.last_review_at, now_ms);
    let (again_s, hard_s, good_s, easy_s) = raw_candidate_stabilities(card, elapsed_days);
    let (again_sec, hard_sec, good_sec, easy_sec) =
        monotonic_intervals(card.state, again_s, hard_s, good_s, easy_s, retention);

    let (next_stability, interval_seconds, next_state, next_lapses) = match rating {
        FsrsRating::Again => {
            let state = match card.state {
                FsrsState::Review | FsrsState::Relearning => FsrsState::Relearning,
                FsrsState::New | FsrsState::Learning => FsrsState::Learning,
            };
            let lapses = if card.state == FsrsState::Review {
                card.lapses.saturating_add(1)
            } else {
                card.lapses
            };
            (again_s, again_sec, state, lapses)
        }
        FsrsRating::Hard => {
            let state = match card.state {
                FsrsState::New | FsrsState::Learning => FsrsState::Learning,
                FsrsState::Review | FsrsState::Relearning => FsrsState::Review,
            };
            (hard_s, hard_sec, state, card.lapses)
        }
        FsrsRating::Good => (good_s, good_sec, FsrsState::Review, card.lapses),
        FsrsRating::Easy => (easy_s, easy_sec, FsrsState::Review, card.lapses),
    };

    let next_difficulty = next_difficulty_value(card, rating);
    let scheduled_days = seconds_to_days_f64(interval_seconds);
    let due_at = now_ms.saturating_add(interval_seconds.saturating_mul(MILLIS_PER_SECOND));

    FsrsOutcome {
        next: FsrsSnapshot {
            state: next_state,
            stability: sanitize_stability(next_stability),
            difficulty: sanitize_difficulty(next_difficulty),
            elapsed_days,
            scheduled_days,
            reps: card.reps.saturating_add(1),
            lapses: next_lapses,
            due_at,
            last_review_at: Some(now_ms),
        },
        interval_seconds,
    }
}

/// Computes backend next-interval previews for all four ratings at `now_ms`.
#[must_use]
pub fn preview_intervals(
    card: &FsrsSnapshot,
    now_ms: i64,
    desired_retention: f64,
) -> FsrsIntervalPreviews {
    let preview = |rating: FsrsRating| {
        let outcome = schedule_review(card, rating, now_ms, desired_retention);
        FsrsIntervalPreview {
            interval_seconds: outcome.interval_seconds,
            due_at: outcome.next.due_at,
        }
    };
    FsrsIntervalPreviews {
        again: preview(FsrsRating::Again),
        hard: preview(FsrsRating::Hard),
        good: preview(FsrsRating::Good),
        easy: preview(FsrsRating::Easy),
    }
}

#[cfg(test)]
mod tests;
