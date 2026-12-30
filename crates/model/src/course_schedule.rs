//! Course schedules, unit study amounts, proportional distribution, and today/overdue views.
//!
//! A course may keep one shared schedule (`startDate`, `targetDate`, `studyDays`) and
//! each unit (`BlockType::Unit`) may carry an optional study `amount` (`1..=100_000`),
//! `amountUnit` (`minutes`, `pages`, `problems`), and shared `scheduledDate`
//! (`YYYY-MM-DD`) in `Block.fields`. Learners can also override their own personal
//! `plannedDate` in `unit_progress`, visible only to themselves; `effectiveDate` resolves
//! as `myPlannedDate.or(scheduledDate)`.
//!
//! Overdue incomplete units are never automatically shifted forward as time passes: they
//! stay on their scheduled dates and surface as `overdue` until completed or manually
//! redistributed.

mod plan;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::JsonMap;
use crate::diary::DiaryDate;
use crate::refusal::{RefusalReason, Refusals};
use plan::deserialize_required_option;
pub use plan::{
    CourseOutlineNodes, CourseScheduleView, LearningTodayItem, RedistributePlan,
    RedistributeScheduleRequest, ScheduledUnit, UnitWeight, WorkspaceLearningToday,
    build_course_schedule_view, build_workspace_learning_today, distribute_units, outline_units,
    study_dates_in_range, today_in_time_zone,
};

/// The field of a unit block that holds its study amount (`1..=100_000`).
pub const UNIT_AMOUNT_FIELD: &str = "amount";

/// The field of a unit block that holds the unit of its study amount (`AmountUnit`).
pub const UNIT_AMOUNT_UNIT_FIELD: &str = "amountUnit";

/// The field of a unit block that holds its shared scheduled date (`YYYY-MM-DD`).
pub const UNIT_SCHEDULED_DATE_FIELD: &str = "scheduledDate";

/// Minimum study amount a unit may carry when set.
pub const UNIT_AMOUNT_MIN: u32 = 1;

/// Maximum study amount a unit may carry when set.
pub const UNIT_AMOUNT_MAX: u32 = 100_000;

/// Maximum span in days between a schedule's start date and target date (10 years).
///
/// Keeps date-range iteration bounded while accommodating multi-year curricula.
pub const MAX_SCHEDULE_SPAN_DAYS: i64 = 3_660;

/// Study-days bitmask bit for Monday (bit 0).
pub const STUDY_DAYS_MONDAY: u8 = 1 << 0;
/// Study-days bitmask bit for Tuesday (bit 1).
pub const STUDY_DAYS_TUESDAY: u8 = 1 << 1;
/// Study-days bitmask bit for Wednesday (bit 2).
pub const STUDY_DAYS_WEDNESDAY: u8 = 1 << 2;
/// Study-days bitmask bit for Thursday (bit 3).
pub const STUDY_DAYS_THURSDAY: u8 = 1 << 3;
/// Study-days bitmask bit for Friday (bit 4).
pub const STUDY_DAYS_FRIDAY: u8 = 1 << 4;
/// Study-days bitmask bit for Saturday (bit 5).
pub const STUDY_DAYS_SATURDAY: u8 = 1 << 5;
/// Study-days bitmask bit for Sunday (bit 6).
pub const STUDY_DAYS_SUNDAY: u8 = 1 << 6;
/// Study-days bitmask covering Monday through Friday (`31`).
pub const STUDY_DAYS_WEEKDAYS: u8 = 0b001_1111;
/// Study-days bitmask covering every day of the week (`127`).
pub const STUDY_DAYS_ALL: u8 = 0b111_1111;

const DATE_INVALID: &str = "a date must be a valid calendar day written as YYYY-MM-DD";
const AMOUNT_OUT_OF_RANGE: &str = "amount must be an integer from 1 to 100000";
const STUDY_DAYS_INVALID: &str = "studyDays must be a weekday bitmask from 1 to 127";
const TARGET_BEFORE_START: &str = "targetDate must be on or after the start date";
const SPAN_TOO_LONG: &str = "schedule span must be at most 3660 days";
const NO_STUDY_DAYS_IN_RANGE: &str =
    "no selected study day falls between the start date and targetDate";
const TARGET_REQUIRED: &str = "targetDate is required when the course has no saved schedule";
const STUDY_DAYS_REQUIRED: &str = "studyDays is required when the course has no saved schedule";

/// Unit of measure for a course unit's study amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AmountUnit {
    /// Study duration in minutes.
    Minutes,
    /// Study volume in pages.
    Pages,
    /// Study volume in problems or exercises.
    Problems,
}

impl AmountUnit {
    /// Every supported unit of study amount.
    pub const ALL: [Self; 3] = [Self::Minutes, Self::Pages, Self::Problems];

    /// Returns the wire and storage string form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minutes => "minutes",
            Self::Pages => "pages",
            Self::Problems => "problems",
        }
    }
}

impl fmt::Display for AmountUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when text does not name an [`AmountUnit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("amountUnit must be one of minutes, pages, or problems")]
pub struct ParseAmountUnitError;

impl FromStr for AmountUnit {
    type Err = ParseAmountUnitError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|unit| unit.as_str() == text)
            .ok_or(ParseAmountUnitError)
    }
}

/// Non-empty set of study weekdays encoded as a 7-bit mask (`1..=127`, Mon=1 .. Sun=64).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StudyDays(u8);

impl StudyDays {
    /// Creates a [`StudyDays`] bitmask if `bits` lies in `1..=127`.
    #[must_use]
    pub const fn try_new(bits: u8) -> Option<Self> {
        if bits >= 1 && bits <= STUDY_DAYS_ALL {
            Some(Self(bits))
        } else {
            None
        }
    }

    /// Returns the raw bitmask (`1..=127`).
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Returns whether `date` falls on a selected study weekday.
    #[must_use]
    pub fn includes_date(self, date: DiaryDate) -> bool {
        let bit = match date.civil_date().weekday() {
            jiff::civil::Weekday::Monday => STUDY_DAYS_MONDAY,
            jiff::civil::Weekday::Tuesday => STUDY_DAYS_TUESDAY,
            jiff::civil::Weekday::Wednesday => STUDY_DAYS_WEDNESDAY,
            jiff::civil::Weekday::Thursday => STUDY_DAYS_THURSDAY,
            jiff::civil::Weekday::Friday => STUDY_DAYS_FRIDAY,
            jiff::civil::Weekday::Saturday => STUDY_DAYS_SATURDAY,
            jiff::civil::Weekday::Sunday => STUDY_DAYS_SUNDAY,
        };
        (self.0 & bit) != 0
    }

    /// Returns the first study day from `day` on, `day` among them; `None` past the calendar.
    #[must_use]
    pub fn first_from(self, day: DiaryDate) -> Option<DiaryDate> {
        let mut week = (0..7).map_while(|offset| day.plus_days(offset));
        week.find(|&day| self.includes_date(day))
    }
}

/// Tri-state patch change for an optional field: keep existing, clear (`null`), or set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FieldChange<T> {
    /// Leave the existing value untouched.
    #[default]
    Keep,
    /// Clear the stored value (`null` in JSON).
    Clear,
    /// Replace the stored value.
    Set(T),
}

impl<T> FieldChange<T> {
    /// Returns `true` when this change leaves the stored field untouched.
    #[must_use]
    pub const fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }
}

/// Serializing `Keep` produces JSON `null` (lossy against `Clear`); enclosing patch
/// structs MUST annotate `#[serde(skip_serializing_if = "FieldChange::is_keep")]` so
/// omitted and cleared fields stay distinct on the wire.
impl<T: Serialize> Serialize for FieldChange<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Keep | Self::Clear => serializer.serialize_none(),
            Self::Set(value) => value.serialize(serializer),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FieldChange<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<T>::deserialize(deserializer)?.map_or(Self::Clear, Self::Set))
    }
}

/// Whether `field` in `fields` is a valid stored unit amount (`1..=100_000`).
pub(crate) fn is_unit_amount_field(fields: &JsonMap, field: &str) -> bool {
    fields
        .0
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .is_some_and(|n| (UNIT_AMOUNT_MIN..=UNIT_AMOUNT_MAX).contains(&n))
}

/// Whether `field` in `fields` is a valid stored [`AmountUnit`] string.
pub(crate) fn is_amount_unit_field(fields: &JsonMap, field: &str) -> bool {
    matches!(fields.0.get(field), Some(Value::String(s)) if s.parse::<AmountUnit>().is_ok())
}

/// Reads the optional study amount from a block's `fields`.
#[must_use]
pub(crate) fn unit_amount(fields: &JsonMap) -> Option<u32> {
    fields
        .0
        .get(UNIT_AMOUNT_FIELD)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (UNIT_AMOUNT_MIN..=UNIT_AMOUNT_MAX).contains(n))
}

/// Reads the optional [`AmountUnit`] from a block's `fields`.
#[must_use]
pub(crate) fn unit_amount_unit(fields: &JsonMap) -> Option<AmountUnit> {
    fields
        .get_str(UNIT_AMOUNT_UNIT_FIELD)
        .and_then(|text| text.parse().ok())
}

/// Reads the optional shared `scheduledDate` (`YYYY-MM-DD`) from a block's `fields`.
#[must_use]
pub(crate) fn unit_scheduled_date(fields: &JsonMap) -> Option<String> {
    fields
        .get_str(UNIT_SCHEDULED_DATE_FIELD)
        .filter(|text| text.parse::<DiaryDate>().is_ok())
        .map(str::to_owned)
}

/// Validates an optional `amount` value (`1..=100_000`), recording a refusal at `/amount`.
pub(crate) fn refuse_unit_amount(refused: &mut Refusals, amount: Option<i64>) {
    if let Some(value) = amount {
        let min = i64::from(UNIT_AMOUNT_MIN);
        let max = i64::from(UNIT_AMOUNT_MAX);
        if !(min..=max).contains(&value) {
            refused.refuse("amount", RefusalReason::OutOfRange, AMOUNT_OUT_OF_RANGE);
        }
    }
}

/// Validates an optional `scheduledDate` string as a calendar date (`YYYY-MM-DD`).
pub(crate) fn refuse_unit_scheduled_date(refused: &mut Refusals, date: Option<&str>) {
    if let Some(text) = date
        && text.parse::<DiaryDate>().is_err()
    {
        refused.refuse("scheduledDate", RefusalReason::InvalidFormat, DATE_INVALID);
    }
}

/// Stored shared study schedule of a course.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CourseSchedule {
    /// Start date of the study period (`YYYY-MM-DD`).
    pub start_date: String,
    /// Target completion date of the study period (`YYYY-MM-DD`).
    pub target_date: String,
    /// Weekday bitmask (`1..=127`; bit 0 = Monday .. bit 6 = Sunday).
    #[schema(minimum = 1, maximum = 127)]
    pub study_days: u8,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// Request body for creating or updating a course's shared schedule.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CourseScheduleUpdate {
    /// Start date of the study period (`YYYY-MM-DD`).
    pub start_date: String,
    /// Target completion date (`YYYY-MM-DD`), on or after `startDate`.
    pub target_date: String,
    /// Weekday bitmask (`1..=127`; bit 0 = Monday .. bit 6 = Sunday).
    #[schema(value_type = u8, minimum = 1, maximum = 127)]
    pub study_days: i32,
    /// When `true`, immediately assigns shared `scheduledDate` values across all live
    /// units proportionally by study amount. Left out, `false`.
    #[serde(default)]
    pub auto_assign: bool,
}

/// Validated course schedule ready for persistence and optional auto-assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidatedCourseSchedule {
    /// Start date of the study period.
    pub start_date: DiaryDate,
    /// Target end date of the study period.
    pub target_date: DiaryDate,
    /// Validated weekday bitmask.
    pub study_days: StudyDays,
    /// Whether to immediately distribute all live units across the period.
    pub auto_assign: bool,
}

/// Property key carrying a built-in course template's example shared schedule until copied.
pub const TEMPLATE_SCHEDULE_PROPERTY: &str = "templateSchedule";

impl ValidatedCourseSchedule {
    /// Shifts `start_date` and `target_date` by `days` calendar days (preserving span
    /// and `study_days`), returning `None` if shifting leaves calendar bounds or produces
    /// a window with no matching study day.
    #[must_use]
    pub fn try_shifted(self, days: i64) -> Option<Self> {
        if days == 0 {
            return Some(self);
        }
        let delta = i32::try_from(days).ok()?;
        let start_date = self.start_date.plus_days(delta)?;
        let target_date = self.target_date.plus_days(delta)?;
        has_study_day_in_range(start_date, target_date, self.study_days).then_some(Self {
            start_date,
            target_date,
            ..self
        })
    }
}

impl CourseSchedule {
    /// Parses a stored [`CourseSchedule`] into a [`ValidatedCourseSchedule`] with
    /// `auto_assign: false`, returning `None` if dates or `study_days` are invalid.
    #[must_use]
    pub fn to_validated(&self) -> Option<ValidatedCourseSchedule> {
        let update = CourseScheduleUpdate {
            start_date: self.start_date.clone(),
            target_date: self.target_date.clone(),
            study_days: i32::from(self.study_days),
            auto_assign: false,
        };
        update.check_request().ok()
    }
}

/// Shifts a unit's shared `scheduledDate` field (`YYYY-MM-DD`) by `days` calendar days.
/// Leaves the field unchanged when `days == 0`, absent, malformed, or out of calendar bounds.
pub fn shift_unit_scheduled_date(fields: &mut JsonMap, days: i64) {
    if days == 0 {
        return;
    }
    let Ok(delta) = i32::try_from(days) else {
        return;
    };
    let Some(Value::String(raw)) = fields.0.get_mut(UNIT_SCHEDULED_DATE_FIELD) else {
        return;
    };
    if let Ok(date) = raw.parse::<DiaryDate>()
        && let Some(moved) = date.plus_days(delta)
    {
        *raw = moved.to_string();
    }
}

impl CourseScheduleUpdate {
    /// Validates the schedule dates, weekday mask, span limit, and non-empty study days.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field (`/startDate`, `/targetDate`,
    /// `/studyDays`).
    pub fn check_request(&self) -> Result<ValidatedCourseSchedule, Refusals> {
        let mut refused = Refusals::new();
        let start = parse_date_field(&mut refused, "startDate", &self.start_date);
        let target = parse_date_field(&mut refused, "targetDate", &self.target_date);
        let study_days = parse_study_days(&mut refused, self.study_days);
        validate_schedule_window(&mut refused, start, target, study_days);
        let (Some(start_date), Some(target_date), Some(study_days)) = (start, target, study_days)
        else {
            return Err(refused);
        };
        refused.into_result()?;
        Ok(ValidatedCourseSchedule {
            start_date,
            target_date,
            study_days,
            auto_assign: self.auto_assign,
        })
    }
}

/// Request body for setting or clearing the caller's personal planned date on a unit.
///
/// The `plannedDate` member is required on the wire (`null` clears the personal override;
/// an omitted key `{}` is rejected with 400).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnitScheduleUpdate {
    /// Personal planned date (`YYYY-MM-DD`), or `null` to clear the personal override and
    /// revert to the unit's shared `scheduledDate`.
    #[serde(deserialize_with = "deserialize_required_option")]
    pub planned_date: Option<String>,
}

impl UnitScheduleUpdate {
    /// Validates `plannedDate` if present.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming `/plannedDate` when the text is not a valid `YYYY-MM-DD`
    /// calendar date.
    pub fn check_request(&self) -> Result<Option<DiaryDate>, Refusals> {
        let Some(raw) = &self.planned_date else {
            return Ok(None);
        };
        let mut refused = Refusals::new();
        let parsed = parse_date_field(&mut refused, "plannedDate", raw);
        refused.into_result()?;
        Ok(parsed)
    }
}

fn parse_date_field(refused: &mut Refusals, member: &str, text: &str) -> Option<DiaryDate> {
    if let Ok(date) = text.parse::<DiaryDate>() {
        Some(date)
    } else {
        refused.refuse(member, RefusalReason::InvalidFormat, DATE_INVALID);
        None
    }
}

fn parse_study_days(refused: &mut Refusals, raw: i32) -> Option<StudyDays> {
    u8::try_from(raw)
        .ok()
        .and_then(StudyDays::try_new)
        .or_else(|| {
            refused.refuse("studyDays", RefusalReason::OutOfRange, STUDY_DAYS_INVALID);
            None
        })
}

fn validate_schedule_window(
    refused: &mut Refusals,
    start: Option<DiaryDate>,
    target: Option<DiaryDate>,
    study_days: Option<StudyDays>,
) {
    let (Some(start), Some(target)) = (start, target) else {
        return;
    };
    if target < start {
        refused.refuse("targetDate", RefusalReason::Invalid, TARGET_BEFORE_START);
        return;
    }
    let span = start
        .civil_date()
        .until(target.civil_date())
        .map_or(i64::MAX, |s| i64::from(s.get_days()));
    if span > MAX_SCHEDULE_SPAN_DAYS {
        refused.refuse("targetDate", RefusalReason::TooLong, SPAN_TOO_LONG);
        return;
    }
    if let Some(days) = study_days
        && !has_study_day_in_range(start, target, days)
    {
        refused.refuse("studyDays", RefusalReason::Invalid, NO_STUDY_DAYS_IN_RANGE);
    }
}

fn has_study_day_in_range(start: DiaryDate, target: DiaryDate, days: StudyDays) -> bool {
    days.first_from(start).is_some_and(|day| day <= target)
}

#[cfg(test)]
mod tests;
