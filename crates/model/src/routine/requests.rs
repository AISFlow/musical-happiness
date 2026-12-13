//! The bodies a client sends for routines and their days, and how they are checked.

use serde::Deserialize;

use super::{
    ROUTINE_BACKFILL_DAYS, ROUTINE_ICON_MAX_CHARS, ROUTINE_NOTE_MAX_CHARS, ROUTINE_RANGE_MAX_DAYS,
    ROUTINE_TITLE_MAX_CHARS, ROUTINE_UNIT_MAX_CHARS, ROUTINE_VALUE_MAX, RoutineColor, RoutineKind,
};
use crate::date_value::days_between;
use crate::refusal::{RefusalReason, Refusals};

/// A routine to make.
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateRoutine {
    /// Its title (1–80 characters).
    #[schema(min_length = 1, max_length = 80)]
    pub title: String,
    /// Its icon: an emoji or a short token (at most 16 characters).
    #[serde(default)]
    #[schema(max_length = 16)]
    pub icon: String,
    /// Its color (default `green`).
    #[serde(default)]
    pub color: RoutineColor,
    /// What it counts: a habit checked off, or a quantity.
    pub kind: RoutineKind,
    /// The unit of a metric (at most 24 characters); a habit has none.
    #[serde(default)]
    #[schema(max_length = 24)]
    pub unit: String,
    /// The value that makes a day of a metric done (greater than 0, at most 1,000,000;
    /// default 1). A habit's is 1.
    #[serde(default)]
    #[schema(exclusive_minimum = 0.0, maximum = 1_000_000.0)]
    pub target_value: Option<f64>,
    /// On how many days of a week it is to be done (1–7, default 5).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 7)]
    pub target_days_per_week: Option<u8>,
}

/// A routine to make, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRoutine {
    /// Its title, trimmed.
    pub title: String,
    /// Its icon, trimmed.
    pub icon: String,
    /// Its color.
    pub color: RoutineColor,
    /// What it counts.
    pub kind: RoutineKind,
    /// Its unit, trimmed; empty for a habit.
    pub unit: String,
    /// Its target value.
    pub target_value: f64,
    /// Its target days of a week.
    pub target_days_per_week: u8,
}

/// What changes of a routine. What it counts does not: its days would mean another thing.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchRoutine {
    /// A new title.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 80)]
    pub title: Option<String>,
    /// A new icon.
    #[serde(default)]
    #[schema(max_length = 16)]
    pub icon: Option<String>,
    /// A new color.
    #[serde(default)]
    pub color: Option<RoutineColor>,
    /// A new unit (a metric's alone).
    #[serde(default)]
    #[schema(max_length = 24)]
    pub unit: Option<String>,
    /// A new target value (a metric's alone).
    #[serde(default)]
    #[schema(exclusive_minimum = 0.0, maximum = 1_000_000.0)]
    pub target_value: Option<f64>,
    /// A new number of target days of a week.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 7)]
    pub target_days_per_week: Option<u8>,
    /// A new place among the workspace's routines.
    #[serde(default)]
    pub sort_order: Option<i32>,
    /// `true` archives it, `false` brings it back.
    #[serde(default)]
    pub archived: Option<bool>,
}

/// What changes of a routine, checked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutineChange {
    /// A new title.
    pub title: Option<String>,
    /// A new icon.
    pub icon: Option<String>,
    /// A new color.
    pub color: Option<RoutineColor>,
    /// A new unit.
    pub unit: Option<String>,
    /// A new target value.
    pub target_value: Option<f64>,
    /// A new number of target days.
    pub target_days_per_week: Option<u8>,
    /// A new place.
    pub sort_order: Option<i32>,
    /// Archived or brought back.
    pub archived: Option<bool>,
}

/// One member's day of a routine to write.
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutRoutineLog {
    /// The value: for a habit `1` (done) or `0` (not); for a metric 0 to 1,000,000. `0`
    /// takes the day away, its note with it.
    #[schema(minimum = 0.0, maximum = 1_000_000.0)]
    pub value: f64,
    /// A note of the day (at most 280 characters). Omitted (or null), an existing note of
    /// that day is kept; empty string clears it.
    #[serde(default)]
    #[schema(max_length = 280)]
    pub note: Option<String>,
}

/// One member's day of a routine to write, checked: `None` takes the day away.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutineLogWrite {
    /// The value, greater than 0.
    pub value: f64,
    /// The note, trimmed; `None` keeps an existing note on update (empty on insert).
    pub note: Option<String>,
}

/// Whether a text of a request may be blank.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blank {
    Refused,
    Allowed,
}

fn check_text(
    text: &str,
    member: &str,
    max: usize,
    blank: Blank,
    refused: &mut Refusals,
) -> String {
    let trimmed = text.trim();
    if blank == Blank::Refused && trimmed.is_empty() {
        refused.refuse(
            member,
            RefusalReason::Required,
            format!("{member} is required"),
        );
    } else if trimmed.chars().count() > max {
        refused.refuse(
            member,
            RefusalReason::TooLong,
            format!("{member} has at most {max} characters"),
        );
    } else if trimmed.chars().any(char::is_control) {
        refused.refuse(
            member,
            RefusalReason::InvalidCharacters,
            format!("{member} holds a control character"),
        );
    }
    trimmed.to_owned()
}

fn check_target_value(value: f64, refused: &mut Refusals) {
    if !(value.is_finite() && value > 0.0 && value <= ROUTINE_VALUE_MAX) {
        refused.refuse(
            "targetValue",
            RefusalReason::Invalid,
            "targetValue is greater than 0 and at most 1000000",
        );
    }
}

fn check_target_days(days: u8, refused: &mut Refusals) {
    if !(1..=7).contains(&days) {
        refused.refuse(
            "targetDaysPerWeek",
            RefusalReason::Invalid,
            "targetDaysPerWeek is 1 to 7",
        );
    }
}

impl CreateRoutine {
    /// The routine to make.
    ///
    /// # Errors
    ///
    /// Refuses a blank or long title, a long icon or unit, a control character, a unit
    /// or a target value other than 1 on a habit, and a target out of its range.
    pub fn check_request(&self) -> Result<NewRoutine, Refusals> {
        let mut refused = Refusals::new();
        let title = check_text(
            &self.title,
            "title",
            ROUTINE_TITLE_MAX_CHARS,
            Blank::Refused,
            &mut refused,
        );
        let icon = check_text(
            &self.icon,
            "icon",
            ROUTINE_ICON_MAX_CHARS,
            Blank::Allowed,
            &mut refused,
        );
        let unit = check_text(
            &self.unit,
            "unit",
            ROUTINE_UNIT_MAX_CHARS,
            Blank::Allowed,
            &mut refused,
        );
        let target_value = self.target_value.unwrap_or(1.0);
        check_target_value(target_value, &mut refused);
        if self.kind == RoutineKind::Check {
            if !unit.is_empty() {
                refused.refuse("unit", RefusalReason::Invalid, "a habit has no unit");
            }
            if target_value.to_bits() != 1.0_f64.to_bits() {
                refused.refuse(
                    "targetValue",
                    RefusalReason::Invalid,
                    "a habit's target is 1",
                );
            }
        }
        let target_days_per_week = self.target_days_per_week.unwrap_or(5);
        check_target_days(target_days_per_week, &mut refused);
        refused.into_result()?;
        Ok(NewRoutine {
            title,
            icon,
            color: self.color,
            kind: self.kind,
            unit,
            target_value,
            target_days_per_week,
        })
    }
}

impl PatchRoutine {
    /// What changes of a routine of `kind`.
    ///
    /// # Errors
    ///
    /// Refuses what [`CreateRoutine::check_request`] refuses of the members given.
    pub fn check_request(&self, kind: RoutineKind) -> Result<RoutineChange, Refusals> {
        let mut refused = Refusals::new();
        let mut change = RoutineChange {
            color: self.color,
            sort_order: self.sort_order,
            archived: self.archived,
            ..RoutineChange::default()
        };
        if let Some(title) = &self.title {
            let max = ROUTINE_TITLE_MAX_CHARS;
            change.title = Some(check_text(
                title,
                "title",
                max,
                Blank::Refused,
                &mut refused,
            ));
        }
        if let Some(icon) = &self.icon {
            let max = ROUTINE_ICON_MAX_CHARS;
            change.icon = Some(check_text(icon, "icon", max, Blank::Allowed, &mut refused));
        }
        if let Some(unit) = &self.unit {
            let unit_max = ROUTINE_UNIT_MAX_CHARS;
            let checked = check_text(unit, "unit", unit_max, Blank::Allowed, &mut refused);
            if kind == RoutineKind::Check && !checked.is_empty() {
                refused.refuse("unit", RefusalReason::Invalid, "a habit has no unit");
            }
            change.unit = Some(checked);
        }
        if let Some(target) = self.target_value {
            check_target_value(target, &mut refused);
            if kind == RoutineKind::Check && target.to_bits() != 1.0_f64.to_bits() {
                refused.refuse(
                    "targetValue",
                    RefusalReason::Invalid,
                    "a habit's target is 1",
                );
            }
            change.target_value = Some(target);
        }
        if let Some(days) = self.target_days_per_week {
            check_target_days(days, &mut refused);
            change.target_days_per_week = Some(days);
        }
        refused.into_result()?;
        Ok(change)
    }
}

impl PutRoutineLog {
    /// The day to write for a routine of `kind`: `None` for a value of 0, which takes it
    /// away.
    ///
    /// # Errors
    ///
    /// Refuses a value that is not finite, below 0 or above 1,000,000, a habit's value
    /// other than 0 or 1, and a long note or one with a control character other than a
    /// line break.
    pub fn check_request(&self, kind: RoutineKind) -> Result<Option<RoutineLogWrite>, Refusals> {
        let mut refused = Refusals::new();
        let value = self.value;
        if !(value.is_finite() && (0.0..=ROUTINE_VALUE_MAX).contains(&value)) {
            refused.refuse("value", RefusalReason::Invalid, "value is 0 to 1000000");
        } else if kind == RoutineKind::Check && (value > 1.0 || (value > 0.0 && value < 1.0)) {
            refused.refuse("value", RefusalReason::Invalid, "a habit's day is 0 or 1");
        }
        let note = self.note.as_deref().map(str::trim);
        if let Some(note) = note {
            if note.chars().count() > ROUTINE_NOTE_MAX_CHARS {
                refused.refuse(
                    "note",
                    RefusalReason::TooLong,
                    "note has at most 280 characters",
                );
            } else if note.chars().any(|ch| ch.is_control() && ch != '\n') {
                refused.refuse(
                    "note",
                    RefusalReason::InvalidCharacters,
                    "note holds a control character",
                );
            }
        }
        refused.into_result()?;
        Ok((value > 0.0).then(|| RoutineLogWrite {
            value,
            note: note.map(str::to_owned),
        }))
    }
}

/// Whether `date` is a day a member may write on `today`: a day of the calendar from
/// [`ROUTINE_BACKFILL_DAYS`] − 1 days before today to today.
pub fn check_log_date(date: &str, today: &str) -> bool {
    days_between(date, today).is_some_and(|back| (0..ROUTINE_BACKFILL_DAYS).contains(&back))
}

/// The days `from..=to` of a list of logs, both days of the calendar, `from` not after
/// `to`, spanning at most [`ROUTINE_RANGE_MAX_DAYS`] days.
pub fn check_range(from: &str, to: &str) -> bool {
    days_between(from, to).is_some_and(|days| (0..ROUTINE_RANGE_MAX_DAYS).contains(&days))
}
