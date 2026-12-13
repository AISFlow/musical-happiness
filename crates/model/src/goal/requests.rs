//! The bodies of the goal routes, and the checks that turn them into what is stored.

use serde::Deserialize;

use super::{
    CHECKIN_NOTE_MAX_CHARS, CheckinStatus, GOAL_DESCRIPTION_MAX_CHARS, GOAL_PERIOD_MAX_CHARS,
    GOAL_TITLE_MAX_CHARS, Goal, GoalStatus,
};
use crate::refusal::{RefusalReason, Refusals};
use crate::{is_calendar_date, is_id};

/// The largest `sortOrder` accepted on a goal or a key result, leaving room to append
/// without overflowing `bigint`.
pub const GOAL_SORT_ORDER_MAX: i64 = 1_000_000_000;

/// A goal to make (`createGoal`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateGoal {
    /// Its title (1..=200 characters, one line).
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    /// What it is about (at most 4,000 characters).
    #[serde(default)]
    #[schema(max_length = 4000)]
    pub description: String,
    /// The period it is of (`2026 Q4`; at most 40 characters).
    #[serde(default)]
    #[schema(max_length = 40)]
    pub period_label: String,
    /// The first day it counts from (`YYYY-MM-DD`).
    #[serde(default)]
    pub start_date: Option<String>,
    /// The day it is due (`YYYY-MM-DD`, not before `startDate`).
    #[serde(default)]
    pub due_date: Option<String>,
    /// The goal of the workspace it is aligned under: one that is under no other.
    #[serde(default)]
    pub parent_goal_id: Option<String>,
    /// Who answers for it, a member of the workspace who is no guest; the caller if
    /// left out.
    #[serde(default)]
    pub owner_user_id: Option<String>,
    /// Where it stands; `on_track` if left out.
    #[serde(default)]
    pub status: Option<GoalStatus>,
}

/// A goal checked, ready to store.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewGoal {
    /// Its title, trimmed.
    pub title: String,
    /// Its description, trimmed.
    pub description: String,
    /// Its period label, trimmed.
    pub period_label: String,
    /// Its first day.
    pub start_date: Option<String>,
    /// Its due day.
    pub due_date: Option<String>,
    /// The goal it is aligned under.
    pub parent_goal_id: Option<String>,
    /// Who answers for it; `None` for the caller.
    pub owner_user_id: Option<String>,
    /// Where it stands.
    pub status: GoalStatus,
}

impl CreateGoal {
    /// Checks the goal and trims its text.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusals`] of every member that is blank, too long, holds a
    /// control character, is no day or no identifier, or of a due day before the start.
    pub fn check_request(&self) -> Result<NewGoal, Refusals> {
        let mut refused = Refusals::new();
        let goal = NewGoal {
            title: line("title", &self.title, GOAL_TITLE_MAX_CHARS, &mut refused),
            description: text(
                "description",
                &self.description,
                GOAL_DESCRIPTION_MAX_CHARS,
                &mut refused,
            ),
            period_label: optional_line(
                "periodLabel",
                &self.period_label,
                GOAL_PERIOD_MAX_CHARS,
                &mut refused,
            ),
            start_date: day("startDate", self.start_date.as_deref(), &mut refused),
            due_date: day("dueDate", self.due_date.as_deref(), &mut refused),
            parent_goal_id: identifier(
                "parentGoalId",
                self.parent_goal_id.as_deref(),
                &mut refused,
            ),
            owner_user_id: identifier("ownerUserId", self.owner_user_id.as_deref(), &mut refused),
            status: self.status.unwrap_or_default(),
        };
        days_in_order(
            goal.start_date.as_deref(),
            goal.due_date.as_deref(),
            &mut refused,
        );
        refused.into_result().map(|()| goal)
    }
}

/// A change of a goal (`patchGoal`): what is sent replaces what it had.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchGoal {
    /// A new title.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 200)]
    pub title: Option<String>,
    /// A new description.
    #[serde(default)]
    #[schema(max_length = 4000)]
    pub description: Option<String>,
    /// A new period label.
    #[serde(default)]
    #[schema(max_length = 40)]
    pub period_label: Option<String>,
    /// A new first day; `null` clears it.
    #[serde(default, deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<String>)]
    pub start_date: Option<Option<String>>,
    /// A new due day; `null` clears it.
    #[serde(default, deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<String>)]
    pub due_date: Option<Option<String>>,
    /// A new goal to be aligned under; `null` makes it a goal of its own.
    #[serde(default, deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<String>)]
    pub parent_goal_id: Option<Option<String>>,
    /// A new owner, a member of the workspace who is no guest.
    #[serde(default)]
    pub owner_user_id: Option<String>,
    /// A new status.
    #[serde(default)]
    pub status: Option<GoalStatus>,
    /// A new place among the goals (`0..=1_000_000_000`).
    #[serde(default)]
    #[schema(minimum = 0, maximum = 1_000_000_000)]
    pub sort_order: Option<i64>,
    /// `true` archives it, `false` brings it back (if the workspace has room).
    #[serde(default)]
    pub archived: Option<bool>,
}

/// A change of a goal, checked: applied to the goal as it is in the transaction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoalChange {
    /// A new title.
    pub title: Option<String>,
    /// A new description.
    pub description: Option<String>,
    /// A new period label.
    pub period_label: Option<String>,
    /// A new first day, or none.
    pub start_date: Option<Option<String>>,
    /// A new due day, or none.
    pub due_date: Option<Option<String>>,
    /// A new parent, or none.
    pub parent_goal_id: Option<Option<String>>,
    /// A new owner.
    pub owner_user_id: Option<String>,
    /// A new status.
    pub status: Option<GoalStatus>,
    /// A new place.
    pub sort_order: Option<i64>,
    /// Archived, or brought back.
    pub archived: Option<bool>,
}

impl PatchGoal {
    /// Checks each member that is sent.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusals`] of every member that is blank, too long, holds a
    /// control character, or is no day or no identifier.
    pub fn check_request(&self) -> Result<GoalChange, Refusals> {
        let mut refused = Refusals::new();
        let change = GoalChange {
            title: self
                .title
                .as_deref()
                .map(|title| line("title", title, GOAL_TITLE_MAX_CHARS, &mut refused)),
            description: self.description.as_deref().map(|description| {
                text(
                    "description",
                    description,
                    GOAL_DESCRIPTION_MAX_CHARS,
                    &mut refused,
                )
            }),
            period_label: self.period_label.as_deref().map(|label| {
                optional_line("periodLabel", label, GOAL_PERIOD_MAX_CHARS, &mut refused)
            }),
            start_date: self
                .start_date
                .as_ref()
                .map(|date| day("startDate", date.as_deref(), &mut refused)),
            due_date: self
                .due_date
                .as_ref()
                .map(|date| day("dueDate", date.as_deref(), &mut refused)),
            parent_goal_id: self
                .parent_goal_id
                .as_ref()
                .map(|parent| identifier("parentGoalId", parent.as_deref(), &mut refused)),
            owner_user_id: match self.owner_user_id.as_deref().map(str::trim) {
                Some(owner) if !is_id(owner) => {
                    refused.refuse("ownerUserId", RefusalReason::Invalid, "no user identifier");
                    None
                }
                owner => owner.map(str::to_owned),
            },
            status: self.status,
            sort_order: sort_order(self.sort_order, &mut refused),
            archived: self.archived,
        };
        refused.into_result().map(|()| change)
    }
}

impl GoalChange {
    /// The goal `current` with this change made.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when the change leaves the due day before the first.
    pub fn apply(&self, current: &Goal) -> Result<Goal, Refusals> {
        let mut next = current.clone();
        if let Some(title) = &self.title {
            next.title.clone_from(title);
        }
        if let Some(description) = &self.description {
            next.description.clone_from(description);
        }
        if let Some(label) = &self.period_label {
            next.period_label.clone_from(label);
        }
        if let Some(start) = &self.start_date {
            next.start_date.clone_from(start);
        }
        if let Some(due) = &self.due_date {
            next.due_date.clone_from(due);
        }
        if let Some(parent) = &self.parent_goal_id {
            next.parent_goal_id.clone_from(parent);
        }
        if let Some(owner) = &self.owner_user_id {
            next.owner_user_id.clone_from(owner);
        }
        if let Some(status) = self.status {
            next.status = status;
        }
        if let Some(order) = self.sort_order {
            next.sort_order = order;
        }
        let mut refused = Refusals::new();
        days_in_order(
            next.start_date.as_deref(),
            next.due_date.as_deref(),
            &mut refused,
        );
        refused.into_result().map(|()| next)
    }
}

/// A weekly check-in to post (`createGoalCheckin`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateGoalCheckin {
    /// The light it gives the goal, which becomes the goal's status.
    pub status: CheckinStatus,
    /// What moved this week (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub progress_note: String,
    /// What is in the way (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub blockers_note: String,
    /// What next week is about (at most 2,000 characters).
    #[serde(default)]
    #[schema(max_length = 2000)]
    pub next_focus_note: String,
    /// The progress to record for a goal without key results (`0..=100`); a goal with
    /// them records theirs, and this is ignored.
    #[serde(default)]
    #[schema(minimum = 0, maximum = 100)]
    pub progress_percent: Option<u8>,
}

/// A check-in checked, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGoalCheckin {
    /// Its light.
    pub status: CheckinStatus,
    /// What moved, trimmed.
    pub progress_note: String,
    /// What is in the way, trimmed.
    pub blockers_note: String,
    /// What is next, trimmed.
    pub next_focus_note: String,
    /// The progress for a goal without key results.
    pub progress_percent: Option<u8>,
}

impl CreateGoalCheckin {
    /// Checks the three lines and the progress.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusals`] of a line too long or with a control character, and of
    /// a progress over 100.
    pub fn check_request(&self) -> Result<NewGoalCheckin, Refusals> {
        let mut refused = Refusals::new();
        let note = |member: &str, given: &str, refused: &mut Refusals| {
            text(member, given, CHECKIN_NOTE_MAX_CHARS, refused)
        };
        let checkin = NewGoalCheckin {
            status: self.status,
            progress_note: note("progressNote", &self.progress_note, &mut refused),
            blockers_note: note("blockersNote", &self.blockers_note, &mut refused),
            next_focus_note: note("nextFocusNote", &self.next_focus_note, &mut refused),
            progress_percent: self.progress_percent,
        };
        if checkin
            .progress_percent
            .is_some_and(|percent| percent > 100)
        {
            refused.refuse(
                "progressPercent",
                RefusalReason::Invalid,
                "a progress is 0 to 100",
            );
        }
        refused.into_result().map(|()| checkin)
    }
}

/// A calendar day as a goal keeps it (`YYYY-MM-DD`), or `None` if `text` is none.
#[must_use]
pub fn parse_goal_date(text: &str) -> Option<String> {
    let text = text.trim();
    (text.len() == 10 && is_calendar_date(text)).then(|| text.to_owned())
}

/// A text of one line: required, trimmed, at most `max` characters, no control character.
pub(super) fn line(member: &str, given: &str, max: usize, refused: &mut Refusals) -> String {
    let trimmed = given.trim();
    if trimmed.is_empty() {
        refused.refuse(member, RefusalReason::Required, "it is required");
    }
    checked(member, trimmed, max, char::is_control, refused)
}

/// A text of one line that may be empty.
pub(super) fn optional_line(
    member: &str,
    given: &str,
    max: usize,
    refused: &mut Refusals,
) -> String {
    checked(member, given.trim(), max, char::is_control, refused)
}

/// A text of several lines that may be empty: tabs and line breaks are let through.
fn text(member: &str, given: &str, max: usize, refused: &mut Refusals) -> String {
    let refusing = |ch: char| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t');
    checked(member, given.trim(), max, refusing, refused)
}

fn checked(
    member: &str,
    trimmed: &str,
    max: usize,
    refusing: impl Fn(char) -> bool,
    refused: &mut Refusals,
) -> String {
    if trimmed.chars().count() > max {
        refused.refuse(
            member,
            RefusalReason::TooLong,
            format!("at most {max} characters"),
        );
    }
    if trimmed.chars().any(refusing) {
        refused.refuse(
            member,
            RefusalReason::InvalidCharacters,
            "no control characters",
        );
    }
    trimmed.to_owned()
}

fn day(member: &str, given: Option<&str>, refused: &mut Refusals) -> Option<String> {
    let given = given?;
    let parsed = parse_goal_date(given);
    if parsed.is_none() {
        refused.refuse(member, RefusalReason::InvalidFormat, "a day as YYYY-MM-DD");
    }
    parsed
}

pub(super) fn identifier(
    member: &str,
    given: Option<&str>,
    refused: &mut Refusals,
) -> Option<String> {
    let given = given.map(str::trim).filter(|id| !id.is_empty())?;
    if !is_id(given) {
        refused.refuse(member, RefusalReason::Invalid, "no identifier");
        return None;
    }
    Some(given.to_owned())
}

pub(super) fn sort_order(given: Option<i64>, refused: &mut Refusals) -> Option<i64> {
    let order = given?;
    if !(0..=GOAL_SORT_ORDER_MAX).contains(&order) {
        refused.refuse(
            "sortOrder",
            RefusalReason::Invalid,
            format!("a place is 0 to {GOAL_SORT_ORDER_MAX}"),
        );
        return None;
    }
    Some(order)
}

fn days_in_order(start: Option<&str>, due: Option<&str>, refused: &mut Refusals) {
    if let (Some(start), Some(due)) = (start, due)
        && due < start
    {
        refused.refuse(
            "dueDate",
            RefusalReason::Invalid,
            "the due day is not before the start",
        );
    }
}
