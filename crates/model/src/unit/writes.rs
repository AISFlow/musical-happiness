//! What a unit or chapter is made, moved and changed with: the requests of its writes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::UnitKind;
use crate::body::{Body, BodyChange};
use crate::course_schedule::{
    AmountUnit, FieldChange, UNIT_AMOUNT_FIELD, UNIT_AMOUNT_UNIT_FIELD, UNIT_SCHEDULED_DATE_FIELD,
    refuse_unit_amount, refuse_unit_scheduled_date,
};
use crate::page::refuse_title;
use crate::refusal::{RefusalReason, Refusals};
use crate::{BlockPatch, JsonMap};

/// A unit or chapter to make in a course.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewUnit {
    /// Whether to make a `unit` or a `chapter`. Left out, `unit`.
    pub kind: UnitKind,
    /// The title (at most 16,383 characters). Left out, empty.
    #[schema(max_length = 16_383)]
    pub title: String,
    /// The identifier of the chapter the unit goes below: a chapter of the same course.
    /// Left out or empty, it goes at the top of the course. A chapter must leave this
    /// empty (400 at `/parentId` otherwise).
    pub parent_id: String,
    /// The identifier of the sibling it goes right after: a sibling of the same parent.
    /// Empty for the first place; left out or `null`, the last place.
    pub after: Option<String>,
    /// Optional study amount (`1..=100_000`) for a unit; refused on a chapter (400 at
    /// `/amount`).
    #[schema(value_type = Option<u32>, minimum = 1, maximum = 100_000)]
    pub amount: Option<i64>,
    /// Optional unit of study amount (`minutes`, `pages`, or `problems`) for a unit;
    /// refused on a chapter (400 at `/amountUnit`).
    pub amount_unit: Option<AmountUnit>,
    /// Optional shared scheduled date (`YYYY-MM-DD`) for a unit; refused on a chapter
    /// (400 at `/scheduledDate`).
    pub scheduled_date: Option<String>,
}

/// What a chapter refuses when schedule or study-amount members are supplied.
const CHAPTER_SCHEDULE_FORBIDDEN: &str = "chapters cannot have a study amount or scheduled date";

impl NewUnit {
    /// Checks the shape of the request.
    ///
    /// # Errors
    ///
    /// Returns refusals for an overlong title, study-amount or schedule fields supplied on
    /// a chapter, an out-of-range `amount`, or a malformed `scheduledDate`.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        refuse_title(&mut refused, Some(&self.title));
        if self.kind == UnitKind::Chapter {
            if self.amount.is_some() {
                refused.refuse("amount", RefusalReason::Invalid, CHAPTER_SCHEDULE_FORBIDDEN);
            }
            if self.amount_unit.is_some() {
                refused.refuse(
                    "amountUnit",
                    RefusalReason::Invalid,
                    CHAPTER_SCHEDULE_FORBIDDEN,
                );
            }
            if self.scheduled_date.is_some() {
                refused.refuse(
                    "scheduledDate",
                    RefusalReason::Invalid,
                    CHAPTER_SCHEDULE_FORBIDDEN,
                );
            }
        } else {
            refuse_unit_amount(&mut refused, self.amount);
            refuse_unit_scheduled_date(&mut refused, self.scheduled_date.as_deref());
        }
        refused.into_result()
    }

    /// Returns the unit-specific `fields` map populated from this request.
    ///
    /// Includes any supplied schedule/amount fields even when `self.kind` is a chapter so
    /// [`Block::validate`](crate::Block::validate) enforces `CHAPTER_FIELD_KINDS` at the
    /// store boundary if [`Self::check_request`] was bypassed.
    #[must_use]
    pub fn to_fields(&self) -> JsonMap {
        let mut fields = JsonMap::new();
        if let Some(amount) = self.amount {
            fields.insert(UNIT_AMOUNT_FIELD.to_owned(), Value::from(amount));
        }
        if let Some(amount_unit) = self.amount_unit {
            fields.insert(
                UNIT_AMOUNT_UNIT_FIELD.to_owned(),
                Value::from(amount_unit.as_str()),
            );
        }
        if let Some(scheduled_date) = &self.scheduled_date {
            fields.insert(
                UNIT_SCHEDULED_DATE_FIELD.to_owned(),
                Value::from(scheduled_date.clone()),
            );
        }
        fields
    }
}

/// Where a unit or chapter moves to, within its course. Moving a chapter keeps its units
/// below it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UnitMove {
    /// The identifier of the chapter it goes below: a chapter of the same course. Left
    /// out or empty, it goes to the top of the course. A chapter must leave this empty
    /// (400 at `/parentId` otherwise).
    pub parent_id: String,
    /// The identifier of the sibling it goes right after: another sibling of that
    /// parent. Empty for the first place; left out or `null`, the last place.
    pub after: Option<String>,
}

/// What a new body without `readAt` is refused with.
const READ_AT_MISSING: &str =
    "a new body is sent with readAt, the updatedAt of the unit as it was read";

/// What a unit or chapter is changed to. Absent members stay as they are. Where the
/// node stands in the course does not change here (`moveUnit`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UnitPatch {
    /// The new title (at most 16,383 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 16_383)]
    pub title: Option<String>,
    /// The new body of a unit; `null` takes the body away. Sent only with `readAt`. A
    /// chapter has no body (400 at `/body`).
    #[serde(skip_serializing_if = "BodyChange::is_keep")]
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// The `updatedAt` of the unit as the client read it: if the unit has changed since,
    /// the patch is refused with 409 and changes nothing. Needed with `body`, and
    /// checked whenever it is sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    /// The new study amount (`1..=100_000`) of a unit; `null` clears it. Refused on a
    /// chapter (400 at `/amount`).
    #[serde(skip_serializing_if = "FieldChange::is_keep")]
    #[schema(value_type = Option<u32>, minimum = 1, maximum = 100_000)]
    pub amount: FieldChange<i64>,
    /// The new unit of study amount (`minutes`, `pages`, or `problems`) of a unit; `null`
    /// clears it. Refused on a chapter (400 at `/amountUnit`).
    #[serde(skip_serializing_if = "FieldChange::is_keep")]
    #[schema(value_type = Option<AmountUnit>)]
    pub amount_unit: FieldChange<AmountUnit>,
    /// The new shared scheduled date (`YYYY-MM-DD`) of a unit; `null` clears it. Refused
    /// on a chapter (400 at `/scheduledDate`).
    #[serde(skip_serializing_if = "FieldChange::is_keep")]
    #[schema(value_type = Option<String>)]
    pub scheduled_date: FieldChange<String>,
}

impl UnitPatch {
    /// Checks the shape of the patch as a request sends it, assuming a unit target.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: an overlong title, a new body without
    /// `readAt`, an out-of-range `amount`, or a malformed `scheduledDate`.
    pub fn check_request(&self) -> Result<(), Refusals> {
        self.check_request_for(UnitKind::Unit)
    }

    /// Checks the shape of the patch against the target node's [`UnitKind`].
    ///
    /// # Errors
    ///
    /// Returns every refused member, including study-amount or schedule changes attempted
    /// on a chapter.
    pub fn check_request_for(&self, kind: UnitKind) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !self.body.is_keep() && self.read_at.is_none() {
            refused.refuse("readAt", RefusalReason::Required, READ_AT_MISSING);
        }
        refuse_title(&mut refused, self.title.as_deref());
        if kind == UnitKind::Chapter {
            if !self.amount.is_keep() {
                refused.refuse("amount", RefusalReason::Invalid, CHAPTER_SCHEDULE_FORBIDDEN);
            }
            if !self.amount_unit.is_keep() {
                refused.refuse(
                    "amountUnit",
                    RefusalReason::Invalid,
                    CHAPTER_SCHEDULE_FORBIDDEN,
                );
            }
            if !self.scheduled_date.is_keep() {
                refused.refuse(
                    "scheduledDate",
                    RefusalReason::Invalid,
                    CHAPTER_SCHEDULE_FORBIDDEN,
                );
            }
        } else {
            if let FieldChange::Set(amount) = self.amount {
                refuse_unit_amount(&mut refused, Some(amount));
            }
            if let FieldChange::Set(ref date) = self.scheduled_date {
                refuse_unit_scheduled_date(&mut refused, Some(date));
            }
        }
        refused.into_result()
    }

    /// The patch of the underlying block that does what this patch says.
    #[must_use]
    pub fn into_block_patch(self) -> BlockPatch {
        let mut patch = BlockPatch {
            title: self.title,
            body: self.body,
            read_at: self.read_at,
            ..BlockPatch::default()
        };
        match self.amount {
            FieldChange::Keep => {}
            FieldChange::Clear => patch.deleted_fields.push(UNIT_AMOUNT_FIELD.to_owned()),
            FieldChange::Set(amount) => {
                patch
                    .updated_fields
                    .insert(UNIT_AMOUNT_FIELD.to_owned(), Value::from(amount));
            }
        }
        match self.amount_unit {
            FieldChange::Keep => {}
            FieldChange::Clear => patch.deleted_fields.push(UNIT_AMOUNT_UNIT_FIELD.to_owned()),
            FieldChange::Set(unit) => {
                patch.updated_fields.insert(
                    UNIT_AMOUNT_UNIT_FIELD.to_owned(),
                    Value::from(unit.as_str()),
                );
            }
        }
        match self.scheduled_date {
            FieldChange::Keep => {}
            FieldChange::Clear => patch
                .deleted_fields
                .push(UNIT_SCHEDULED_DATE_FIELD.to_owned()),
            FieldChange::Set(date) => {
                patch
                    .updated_fields
                    .insert(UNIT_SCHEDULED_DATE_FIELD.to_owned(), Value::from(date));
            }
        }
        patch
    }
}
