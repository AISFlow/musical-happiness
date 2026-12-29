//! Personal spaced-repetition reviews (`unit_reviews`) and personal study notes
//! (`unit_notes`) on course units.
//!
//! Every review schedule and note belongs strictly to its learner and is never disclosed
//! to other course members, workspace administrators, organization administrators, or
//! public-link readers.

mod notes;

pub use notes::{
    CreateUnitNote, NewUnitNote, ParseUnitNoteKindError, PatchUnitNote,
    UNIT_NOTE_CONTENT_MAX_CHARS, UnitNote, UnitNoteChange, UnitNoteKind,
};

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::JsonMap;
use crate::date_value::{add_days, days_between, is_calendar_date};
use crate::refusal::{RefusalReason, Refusals};

/// Default spaced-repetition interval sequence in days (`[1, 3, 7, 14, 30]`).
pub const DEFAULT_REVIEW_INTERVALS: [u32; 5] = [1, 3, 7, 14, 30];

/// Minimum review interval in days.
pub const MIN_REVIEW_INTERVAL_DAYS: u32 = 1;

/// Maximum review interval in days (roughly ten years).
pub const MAX_REVIEW_INTERVAL_DAYS: u32 = 3650;

/// Course container property key holding an optional custom review interval sequence.
pub const COURSE_REVIEW_INTERVALS_PROPERTY: &str = "defaultReviewIntervals";

const INTERVAL_OUT_OF_RANGE: &str = "must be between 1 and 3650 days";
const SCHEDULE_REQUIRED: &str = "intervalDays or scheduledDate is required";
const INVALID_DATE: &str = "must be a calendar date (YYYY-MM-DD)";
const DATE_OUT_OF_RANGE: &str = "the resulting date is outside years 1 to 9999";

/// Returns the sorted, deduplicated review interval sequence configured on a course's
/// `properties` under `defaultReviewIntervals`, falling back to
/// [`DEFAULT_REVIEW_INTERVALS`] when absent or invalid.
#[must_use]
pub fn course_review_intervals(properties: &JsonMap) -> Vec<u32> {
    let custom = properties.0.get(COURSE_REVIEW_INTERVALS_PROPERTY);
    let custom = custom.and_then(Value::as_array).map(|items| {
        let mut intervals: Vec<u32> = items
            .iter()
            .filter_map(Value::as_u64)
            .filter_map(|value| u32::try_from(value).ok())
            .filter(|&days| (MIN_REVIEW_INTERVAL_DAYS..=MAX_REVIEW_INTERVAL_DAYS).contains(&days))
            .collect();
        intervals.sort_unstable();
        intervals.dedup();
        intervals
    });
    match custom {
        Some(intervals) if !intervals.is_empty() => intervals,
        _ => DEFAULT_REVIEW_INTERVALS.to_vec(),
    }
}

/// Computes the suggested next review interval in days given the learner's `current`
/// interval (or `None` on initial unit completion) and the course's interval sequence
/// (in any order).
///
/// With the default sequence `[1, 3, 7, 14, 30]`:
/// - `None` → `1`
/// - `Some(1)` → `3`
/// - `Some(3)` → `7`
/// - `Some(7)` → `14`
/// - `Some(14)` → `30`
/// - `Some(30)` or larger → `30`
#[must_use]
pub fn suggested_next_interval_days(current: Option<u32>, intervals: &[u32]) -> u32 {
    let sequence = if intervals.is_empty() {
        DEFAULT_REVIEW_INTERVALS.as_slice()
    } else {
        intervals
    };
    let Some(previous) = current else {
        return sequence
            .iter()
            .copied()
            .min()
            .unwrap_or(DEFAULT_REVIEW_INTERVALS[0]);
    };
    sequence
        .iter()
        .copied()
        .filter(|&candidate| candidate > previous)
        .min()
        .or_else(|| sequence.iter().copied().max())
        .unwrap_or(DEFAULT_REVIEW_INTERVALS[DEFAULT_REVIEW_INTERVALS.len() - 1])
}

/// Filter for listing a learner's course reviews by completion state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewStatusFilter {
    /// Both pending and completed reviews.
    #[default]
    All,
    /// Only reviews whose `completed_at` is `None`.
    Pending,
    /// Only reviews whose `completed_at` is `Some`.
    Completed,
}

impl ReviewStatusFilter {
    /// Returns the query-parameter word for this filter.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pending => "pending",
            Self::Completed => "completed",
        }
    }
}

impl fmt::Display for ReviewStatusFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a review status filter word is not recognized.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("status must be one of pending, completed, or all (got {0:?})")]
pub struct ParseReviewStatusError(pub String);

impl FromStr for ReviewStatusFilter {
    type Err = ParseReviewStatusError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "all" => Ok(Self::All),
            "pending" => Ok(Self::Pending),
            "completed" => Ok(Self::Completed),
            other => Err(ParseReviewStatusError(other.to_owned())),
        }
    }
}

/// One personal spaced-repetition review scheduled for a unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnitReview {
    /// Unique identifier of this review.
    pub id: String,
    /// Identifier of the unit block.
    pub unit_id: String,
    /// Identifier of the course container.
    pub container_id: String,
    /// Scheduled calendar date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Completion time in milliseconds since the Unix epoch; `null` while pending.
    pub completed_at: Option<i64>,
    /// Review interval in days (`1..=3650`).
    pub interval_days: u32,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// Deserializes an explicit `u32` while refusing `null` (omitted fields remain `None`).
fn deserialize_non_null_u32<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u32>, D::Error> {
    u32::deserialize(deserializer).map(Some)
}

/// Deserializes an explicit `String` while refusing `null` (omitted fields remain `None`).
fn deserialize_non_null_string<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

/// Request body for scheduling a personal review on a course unit.
///
/// Provide `intervalDays` (`1..=3650`), `scheduledDate` (`YYYY-MM-DD`), or both. When
/// only `intervalDays` is sent, `scheduledDate` is computed as `today + intervalDays` in
/// the learner's configured time zone (or UTC). When only `scheduledDate` is sent,
/// `intervalDays` is derived from the number of days from `today` clamped to `1..=3650`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleUnitReview {
    /// Review interval in days (`1..=3650`).
    #[serde(default, deserialize_with = "deserialize_non_null_u32")]
    #[schema(value_type = u32, minimum = 1, maximum = 3650)]
    pub interval_days: Option<u32>,
    /// Target calendar date (`YYYY-MM-DD`).
    #[serde(default, deserialize_with = "deserialize_non_null_string")]
    #[schema(value_type = String)]
    pub scheduled_date: Option<String>,
}

/// Validated review schedule ready for storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUnitReview {
    /// Scheduled calendar date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Review interval in days (`1..=3650`).
    pub interval_days: u32,
}

impl ScheduleUnitReview {
    /// Validates the request and resolves `(scheduled_date, interval_days)` against the
    /// learner's current calendar day `today` (`YYYY-MM-DD`).
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] if neither field is set, `intervalDays` is outside
    /// `1..=3650`, `scheduledDate` is not a valid `YYYY-MM-DD` calendar date, or
    /// `today + intervalDays` leaves years 1 to 9999.
    pub fn check_request(&self, today: &str) -> Result<NewUnitReview, Refusals> {
        let mut refused = Refusals::new();
        if self.interval_days.is_none() && self.scheduled_date.is_none() {
            refused.refuse("intervalDays", RefusalReason::Required, SCHEDULE_REQUIRED);
            return Err(refused);
        }
        if let Some(days) = self.interval_days
            && !(MIN_REVIEW_INTERVAL_DAYS..=MAX_REVIEW_INTERVAL_DAYS).contains(&days)
        {
            refused.refuse(
                "intervalDays",
                RefusalReason::Invalid,
                INTERVAL_OUT_OF_RANGE,
            );
        }
        if let Some(date) = &self.scheduled_date
            && !is_calendar_date(date)
        {
            refused.refuse("scheduledDate", RefusalReason::InvalidFormat, INVALID_DATE);
        }
        refused.into_result()?;

        match (self.interval_days, &self.scheduled_date) {
            (Some(interval_days), Some(date)) => Ok(NewUnitReview {
                scheduled_date: date.clone(),
                interval_days,
            }),
            (Some(interval_days), None) => {
                let Some(scheduled_date) = add_days(today, i64::from(interval_days)) else {
                    let mut refused = Refusals::new();
                    refused.refuse("intervalDays", RefusalReason::Invalid, DATE_OUT_OF_RANGE);
                    return Err(refused);
                };
                Ok(NewUnitReview {
                    scheduled_date,
                    interval_days,
                })
            }
            (None, Some(date)) => {
                let delta =
                    days_between(today, date).unwrap_or(i64::from(MIN_REVIEW_INTERVAL_DAYS));
                let clamped = delta.clamp(
                    i64::from(MIN_REVIEW_INTERVAL_DAYS),
                    i64::from(MAX_REVIEW_INTERVAL_DAYS),
                );
                let interval_days = u32::try_from(clamped).unwrap_or(MIN_REVIEW_INTERVAL_DAYS);
                Ok(NewUnitReview {
                    scheduled_date: date.clone(),
                    interval_days,
                })
            }
            (None, None) => unreachable!("checked above"),
        }
    }
}

/// Request body for completing a personal review.
///
/// Send `{}` (or an empty body) to complete the review without scheduling another, or
/// include `scheduleNextIntervalDays` (`1..=3650`) to schedule the follow-up review in
/// the same transaction.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CompleteUnitReview {
    /// Optional interval in days (`1..=3650`) for scheduling the next review atomically.
    #[serde(default, deserialize_with = "deserialize_non_null_u32")]
    #[schema(value_type = u32, minimum = 1, maximum = 3650)]
    pub schedule_next_interval_days: Option<u32>,
}

impl CompleteUnitReview {
    /// Validates `schedule_next_interval_days` and resolves the follow-up [`NewUnitReview`]
    /// against `today` if requested.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming `/scheduleNextIntervalDays` if the interval is outside
    /// `1..=3650` or overflows the calendar.
    pub fn check_request(&self, today: &str) -> Result<Option<NewUnitReview>, Refusals> {
        let Some(days) = self.schedule_next_interval_days else {
            return Ok(None);
        };
        let mut refused = Refusals::new();
        if !(MIN_REVIEW_INTERVAL_DAYS..=MAX_REVIEW_INTERVAL_DAYS).contains(&days) {
            refused.refuse(
                "scheduleNextIntervalDays",
                RefusalReason::Invalid,
                INTERVAL_OUT_OF_RANGE,
            );
            return Err(refused);
        }
        let Some(scheduled_date) = add_days(today, i64::from(days)) else {
            refused.refuse(
                "scheduleNextIntervalDays",
                RefusalReason::Invalid,
                DATE_OUT_OF_RANGE,
            );
            return Err(refused);
        };
        Ok(Some(NewUnitReview {
            scheduled_date,
            interval_days: days,
        }))
    }
}

/// Response returned when completing a personal review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompletedUnitReview {
    /// The completed review record.
    pub review: UnitReview,
    /// Suggested next review interval in days based on the completed review's interval
    /// and the course's interval sequence.
    pub suggested_next_interval_days: u32,
    /// The newly scheduled follow-up review when `scheduleNextIntervalDays` was supplied;
    /// otherwise `null`.
    pub next_review: Option<UnitReview>,
}

/// One pending review due today or overdue for the caller in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TodayReviewItem {
    /// Unique identifier of this review.
    pub id: String,
    /// Identifier of the unit block.
    pub unit_id: String,
    /// Identifier of the course container.
    pub container_id: String,
    /// Current title of the course.
    pub course_title: String,
    /// Current title of the unit.
    pub unit_title: String,
    /// Scheduled calendar date (`YYYY-MM-DD`).
    pub scheduled_date: String,
    /// Review interval in days (`1..=3650`).
    pub interval_days: u32,
    /// Number of days overdue (`0` when due today).
    pub overdue_days: u32,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Suggested next interval in days (`suggested_next_interval_days(Some(interval_days), &review_intervals)`).
    #[serde(default)]
    pub suggested_next_interval_days: u32,
    /// Effective review interval sequence configured on the course.
    #[serde(default)]
    pub review_intervals: Vec<u32>,
}

#[cfg(test)]
mod tests;
