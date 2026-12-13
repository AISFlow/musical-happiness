//! The bodies of the key-result routes, and the checks that turn them into what is
//! stored.

use serde::Deserialize;

use super::requests::{identifier, line, optional_line, sort_order};
use super::{
    GOAL_TITLE_MAX_CHARS, KEY_RESULT_UNIT_MAX_CHARS, KEY_RESULT_VALUE_LIMIT, KEY_RESULT_WEIGHT_MAX,
    KeyResult, KeyResultSource,
};
use crate::refusal::{RefusalReason, Refusals};

/// A key result to add to a goal (`createGoalKeyResult`).
#[derive(Debug, Clone, PartialEq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateKeyResult {
    /// Its title (1..=200 characters, one line).
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    /// The unit of its values (at most 24 characters).
    #[serde(default)]
    #[schema(max_length = 24)]
    pub unit: String,
    /// Where it starts; 0 if left out.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub start_value: Option<f64>,
    /// Its value now, for a manual one; the start if left out.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub current_value: Option<f64>,
    /// Where it is to get to (not the start); 100 if left out.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub target_value: Option<f64>,
    /// Its weight in the goal's progress (`0 < weight <= 100`); 1 if left out.
    #[serde(default)]
    #[schema(exclusive_minimum = 0.0, maximum = 100.0)]
    pub weight: Option<f64>,
    /// Where its value comes from; `manual` if left out.
    #[serde(default)]
    pub source_kind: Option<KeyResultSource>,
    /// The board it reads: required for the board sources, optional for `time_hours`
    /// (the whole workspace without one), refused for `manual`.
    #[serde(default)]
    pub source_container_id: Option<String>,
}

/// A key result checked, ready to store.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewKeyResult {
    /// Its title, trimmed.
    pub title: String,
    /// Its unit, trimmed.
    pub unit: String,
    /// Where it starts.
    pub start_value: f64,
    /// Its value now (replaced by the source's where the writer reads it).
    pub current_value: f64,
    /// Where it is to get to.
    pub target_value: f64,
    /// Its weight.
    pub weight: f64,
    /// Where its value comes from.
    pub source: KeyResultSource,
    /// The board it reads.
    pub source_container_id: Option<String>,
    /// Whether it reads the hours of the whole workspace: `time_hours` with no board,
    /// as chosen ([`KeyResult::whole_workspace`]).
    pub whole_workspace: bool,
}

impl NewKeyResult {
    /// Whether it reads another source than `current` does (another kind, board or
    /// scope), whose value and time of reading say nothing of the new one.
    #[must_use]
    pub fn reads_another_source_than(&self, current: &KeyResult) -> bool {
        self.source != current.source
            || self.source_container_id != current.source_container_id
            || self.whole_workspace != current.whole_workspace
    }
}

impl CreateKeyResult {
    /// Checks the key result.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusals`] of a blank or long title or unit, a value that is no
    /// finite number within ±10¹², a weight out of `(0, 100]`, a target equal to the
    /// start, or a board that the source needs and is not named (or must not be).
    pub fn check_request(&self) -> Result<NewKeyResult, Refusals> {
        let mut refused = Refusals::new();
        let start_value = value("startValue", self.start_value.unwrap_or(0.0), &mut refused);
        let source = self.source_kind.unwrap_or_default();
        let current_value = if source.is_live() {
            if self.current_value.is_some() {
                refused.refuse(
                    "currentValue",
                    RefusalReason::Invalid,
                    "a live key result's value is read from its source",
                );
            }
            start_value
        } else {
            value(
                "currentValue",
                self.current_value.unwrap_or(start_value),
                &mut refused,
            )
        };
        let source_container_id = identifier(
            "sourceContainerId",
            self.source_container_id.as_deref(),
            &mut refused,
        );
        let result = NewKeyResult {
            title: line("title", &self.title, GOAL_TITLE_MAX_CHARS, &mut refused),
            unit: optional_line("unit", &self.unit, KEY_RESULT_UNIT_MAX_CHARS, &mut refused),
            start_value,
            current_value,
            target_value: value(
                "targetValue",
                self.target_value.unwrap_or(100.0),
                &mut refused,
            ),
            weight: weight(self.weight.unwrap_or(1.0), &mut refused),
            source,
            whole_workspace: source == KeyResultSource::TimeHours && source_container_id.is_none(),
            source_container_id,
        };
        result.check_whole(BoardCheck::MustNameBoard, &mut refused);
        refused.into_result().map(|()| result)
    }
}

/// Whether a board source must still name a board, or may stay orphaned after its board
/// went to the trash (`ON DELETE SET NULL`).
#[derive(Clone, Copy)]
enum BoardCheck {
    MustNameBoard,
    KeepOrphaned,
}

impl NewKeyResult {
    /// Refuses what only the members together make wrong.
    fn check_whole(&self, board_check: BoardCheck, refused: &mut Refusals) {
        #[expect(clippy::float_cmp, reason = "the store refuses exactly equal values")]
        let unmoving = self.target_value == self.start_value;
        if unmoving {
            refused.refuse(
                "targetValue",
                RefusalReason::Invalid,
                "the target is not the start",
            );
        }
        match (self.source, self.source_container_id.is_some()) {
            (KeyResultSource::Manual, true) => refused.refuse(
                "sourceContainerId",
                RefusalReason::Invalid,
                "a manual key result reads no board",
            ),
            (source, false)
                if source.needs_board() && matches!(board_check, BoardCheck::MustNameBoard) =>
            {
                refused.refuse(
                    "sourceContainerId",
                    RefusalReason::Required,
                    "this source reads a board",
                );
            }
            _ => {}
        }
    }
}

/// A change of a key result (`patchGoalKeyResult`): what is sent replaces what it had.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchKeyResult {
    /// A new title.
    #[serde(default)]
    #[schema(min_length = 1, max_length = 200)]
    pub title: Option<String>,
    /// A new unit.
    #[serde(default)]
    #[schema(max_length = 24)]
    pub unit: Option<String>,
    /// A new start.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub start_value: Option<f64>,
    /// A new value, for a manual key result.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub current_value: Option<f64>,
    /// A new target.
    #[serde(default)]
    #[schema(minimum = -1_000_000_000_000.0, maximum = 1_000_000_000_000.0)]
    pub target_value: Option<f64>,
    /// A new weight.
    #[serde(default)]
    #[schema(exclusive_minimum = 0.0, maximum = 100.0)]
    pub weight: Option<f64>,
    /// A new source.
    #[serde(default)]
    pub source_kind: Option<KeyResultSource>,
    /// A new board to read; `null` reads none.
    #[serde(default, deserialize_with = "crate::serde_util::nullable_patch")]
    #[schema(value_type = Option<String>)]
    pub source_container_id: Option<Option<String>>,
    /// A new place among the key results of the goal (`0..=1_000_000_000`).
    #[serde(default)]
    #[schema(minimum = 0, maximum = 1_000_000_000)]
    pub sort_order: Option<i64>,
}

/// A change of a key result, checked member by member: applied to the key result as it
/// is in the transaction ([`KeyResultChange::apply`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyResultChange {
    /// A new title.
    pub title: Option<String>,
    /// A new unit.
    pub unit: Option<String>,
    /// A new start.
    pub start_value: Option<f64>,
    /// A new value.
    pub current_value: Option<f64>,
    /// A new target.
    pub target_value: Option<f64>,
    /// A new weight.
    pub weight: Option<f64>,
    /// A new source.
    pub source: Option<KeyResultSource>,
    /// A new board, or none.
    pub source_container_id: Option<Option<String>>,
    /// A new place.
    pub sort_order: Option<i64>,
}

impl PatchKeyResult {
    /// Checks each member that is sent.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusals`] of every member that is blank, too long, no finite
    /// number in its range, or no identifier.
    pub fn check_request(&self) -> Result<KeyResultChange, Refusals> {
        let mut refused = Refusals::new();
        let number = |member: &str, given: Option<f64>, refused: &mut Refusals| {
            given.map(|given| value(member, given, refused))
        };
        let change = KeyResultChange {
            title: self
                .title
                .as_deref()
                .map(|title| line("title", title, GOAL_TITLE_MAX_CHARS, &mut refused)),
            unit: self
                .unit
                .as_deref()
                .map(|unit| optional_line("unit", unit, KEY_RESULT_UNIT_MAX_CHARS, &mut refused)),
            start_value: number("startValue", self.start_value, &mut refused),
            current_value: number("currentValue", self.current_value, &mut refused),
            target_value: number("targetValue", self.target_value, &mut refused),
            weight: self.weight.map(|given| weight(given, &mut refused)),
            source: self.source_kind,
            source_container_id: self
                .source_container_id
                .as_ref()
                .map(|id| identifier("sourceContainerId", id.as_deref(), &mut refused)),
            sort_order: sort_order(self.sort_order, &mut refused),
        };
        refused.into_result().map(|()| change)
    }
}

impl KeyResultChange {
    /// The key result `current` with this change made. A change of source without a
    /// board keeps the board for `time_hours` and drops it for `manual`. A new live source
    /// starts from the start value until it is read: a value read from another says
    /// nothing of it; a manual one keeps the value it had unless one is sent.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] for a target equal to the start, or a source without the
    /// board it needs.
    pub fn apply(&self, current: &KeyResult) -> Result<NewKeyResult, Refusals> {
        let source = self.source.unwrap_or(current.source);
        let board = match &self.source_container_id {
            Some(board) => board.clone(),
            None if source == KeyResultSource::Manual => None,
            None => current.source_container_id.clone(),
        };
        // The whole workspace is a scope chosen, by naming no board or by taking up
        // `time_hours` without one; a board gone to the trash leaves none chosen.
        let chosen_anew = self.source_container_id.is_some() || source != current.source;
        let whole_workspace = source == KeyResultSource::TimeHours
            && board.is_none()
            && (chosen_anew || current.whole_workspace);
        let mut next = NewKeyResult {
            title: self.title.clone().unwrap_or_else(|| current.title.clone()),
            unit: self.unit.clone().unwrap_or_else(|| current.unit.clone()),
            start_value: self.start_value.unwrap_or(current.start_value),
            current_value: self.current_value.unwrap_or(current.current_value),
            target_value: self.target_value.unwrap_or(current.target_value),
            weight: self.weight.unwrap_or(current.weight),
            source,
            source_container_id: board,
            whole_workspace,
        };
        if self.current_value.is_none()
            && next.source.is_live()
            && next.reads_another_source_than(current)
        {
            next.current_value = next.start_value;
        }
        let mut refused = Refusals::new();
        if next.source.is_live() && self.current_value.is_some() {
            refused.refuse(
                "currentValue",
                RefusalReason::Invalid,
                "a live key result's value is read from its source",
            );
        }
        let board_check = if self.moves_source() {
            BoardCheck::MustNameBoard
        } else {
            BoardCheck::KeepOrphaned
        };
        next.check_whole(board_check, &mut refused);
        refused.into_result().map(|()| next)
    }

    /// Whether the change names the board or the source anew, which the writer must be
    /// let read.
    #[must_use]
    pub fn moves_source(&self) -> bool {
        self.source.is_some() || self.source_container_id.is_some()
    }
}

/// A start, current or target value: finite, within [`KEY_RESULT_VALUE_LIMIT`].
fn value(member: &str, given: f64, refused: &mut Refusals) -> f64 {
    if !given.is_finite() || given.abs() > KEY_RESULT_VALUE_LIMIT {
        refused.refuse(
            member,
            RefusalReason::Invalid,
            "a finite number within ±1e12",
        );
        return 0.0;
    }
    given
}

/// A weight: over 0, at most [`KEY_RESULT_WEIGHT_MAX`].
fn weight(given: f64, refused: &mut Refusals) -> f64 {
    if !given.is_finite() || given <= 0.0 || given > KEY_RESULT_WEIGHT_MAX {
        refused.refuse(
            "weight",
            RefusalReason::Invalid,
            "a weight is over 0 and at most 100",
        );
        return 1.0;
    }
    given
}
