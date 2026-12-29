//! A learner's personal notes on a unit: their kinds, and the requests that write and
//! change one.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::refusal::{RefusalReason, Refusals};

use super::deserialize_non_null_string;

/// Maximum length in Unicode scalar values of [`UnitNote::content`].
pub const UNIT_NOTE_CONTENT_MAX_CHARS: usize = 10_000;

const CONTENT_EMPTY: &str = "must not be empty";
const CONTENT_TOO_LONG: &str = "at most 10000 characters";
const CONTENT_CONTROL_CHARS: &str =
    "control characters other than line breaks and tabs are not allowed";

/// Deserializes an explicit [`UnitNoteKind`] while refusing `null`.
fn deserialize_non_null_note_kind<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<UnitNoteKind>, D::Error> {
    UnitNoteKind::deserialize(deserializer).map(Some)
}

/// Category of a learner's personal note on a unit.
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
pub enum UnitNoteKind {
    /// A question to clarify or look up later.
    Question,
    /// A mistake or misconception recorded for review.
    Mistake,
    /// A reflection or summary recorded during review.
    Review,
}

impl UnitNoteKind {
    /// Returns the wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Mistake => "mistake",
            Self::Review => "review",
        }
    }
}

impl fmt::Display for UnitNoteKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a unit note kind word is not recognized.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("kind must be one of question, mistake, or review (got {0:?})")]
pub struct ParseUnitNoteKindError(pub String);

impl FromStr for UnitNoteKind {
    type Err = ParseUnitNoteKindError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "question" => Ok(Self::Question),
            "mistake" => Ok(Self::Mistake),
            "review" => Ok(Self::Review),
            other => Err(ParseUnitNoteKindError(other.to_owned())),
        }
    }
}

/// One personal question, mistake, or review note on a course unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnitNote {
    /// Unique identifier of this note.
    pub id: String,
    /// Identifier of the unit block.
    pub unit_id: String,
    /// Identifier of the course container.
    pub container_id: String,
    /// Category of the note (`question`, `mistake`, or `review`).
    pub kind: UnitNoteKind,
    /// Trimmed note content, 1..=10,000 characters.
    pub content: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// Request body for creating a personal note on a course unit.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateUnitNote {
    /// Category of the note (`question`, `mistake`, or `review`).
    pub kind: UnitNoteKind,
    /// Note content (trimmed non-empty, at most 10,000 characters).
    pub content: String,
}

/// Validated personal note ready for creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUnitNote {
    /// Category of the note.
    pub kind: UnitNoteKind,
    /// Trimmed and validated content.
    pub content: String,
}

impl CreateUnitNote {
    /// Validates and normalizes the note creation payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming `/content` if it is blank after trimming, exceeds
    /// [`UNIT_NOTE_CONTENT_MAX_CHARS`] characters, or contains disallowed control
    /// characters.
    pub fn check_request(&self) -> Result<NewUnitNote, Refusals> {
        let content = validate_note_content(&self.content)?;
        Ok(NewUnitNote {
            kind: self.kind,
            content,
        })
    }
}

/// Request body for updating a personal note on a course unit.
///
/// Omitted fields leave the stored value unchanged; `null` is refused.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchUnitNote {
    /// Replacement note category; omit to keep unchanged.
    #[serde(default, deserialize_with = "deserialize_non_null_note_kind")]
    #[schema(value_type = UnitNoteKind)]
    pub kind: Option<UnitNoteKind>,
    /// Replacement note content (trimmed non-empty, at most 10,000 characters); omit to
    /// keep unchanged.
    #[serde(default, deserialize_with = "deserialize_non_null_string")]
    #[schema(value_type = String)]
    pub content: Option<String>,
}

/// Validated personal note patch ready for storage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnitNoteChange {
    /// Replacement kind if provided.
    pub kind: Option<UnitNoteKind>,
    /// Replacement trimmed content if provided.
    pub content: Option<String>,
}

impl PatchUnitNote {
    /// Validates and normalizes the note patch payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming `/content` if `content` is present and invalid.
    pub fn check_request(&self) -> Result<UnitNoteChange, Refusals> {
        let content = self
            .content
            .as_deref()
            .map(validate_note_content)
            .transpose()?;
        Ok(UnitNoteChange {
            kind: self.kind,
            content,
        })
    }
}

fn validate_note_content(raw: &str) -> Result<String, Refusals> {
    let mut refused = Refusals::new();
    if raw
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        refused.refuse(
            "content",
            RefusalReason::InvalidCharacters,
            CONTENT_CONTROL_CHARS,
        );
        return Err(refused);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        refused.refuse("content", RefusalReason::Required, CONTENT_EMPTY);
    } else if trimmed.chars().count() > UNIT_NOTE_CONTENT_MAX_CHARS {
        refused.refuse("content", RefusalReason::TooLong, CONTENT_TOO_LONG);
    }
    refused.into_result()?;
    Ok(trimmed.to_owned())
}
