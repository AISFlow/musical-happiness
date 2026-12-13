//! Zero-external-script native in-app feedback submission wire types.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::auth::{MAXIMUM_EMAIL_BYTES, is_email_valid};
use crate::refusal::{RefusalReason, Refusals};

/// Maximum length in Unicode scalar values of a feedback `summary`.
pub const FEEDBACK_SUMMARY_MAX_CHARS: usize = 200;

/// Maximum length in Unicode scalar values of a feedback `message`.
pub const FEEDBACK_MESSAGE_MAX_CHARS: usize = 4000;

/// Closed category of a native in-app feedback submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackCategory {
    /// Defect or unexpected behaviour.
    Bug,
    /// Product capability request.
    Feature,
    /// Ergonomics, layout, or clarity feedback.
    Usability,
    /// General feedback.
    #[default]
    Other,
}

impl FeedbackCategory {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "feature",
            Self::Usability => "usability",
            Self::Other => "other",
        }
    }
}

/// Error returned when parsing a [`FeedbackCategory`] fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown feedback category: {0}")]
pub struct ParseFeedbackCategoryError(String);

impl FromStr for FeedbackCategory {
    type Err = ParseFeedbackCategoryError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "bug" => Ok(Self::Bug),
            "feature" => Ok(Self::Feature),
            "usability" => Ok(Self::Usability),
            "other" => Ok(Self::Other),
            other => Err(ParseFeedbackCategoryError(other.to_owned())),
        }
    }
}

/// Request body for `POST /api/v1/feedback`. Collects only what the caller explicitly
/// types; no device telemetry, URL, or user-agent fields are accepted or scraped.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedbackSubmissionRequest {
    /// Feedback category (`bug`, `feature`, `usability`, `other`).
    pub category: FeedbackCategory,
    /// Short one-line summary (1-200 characters).
    #[schema(min_length = 1, max_length = 200)]
    pub summary: String,
    /// Detailed message (1-4000 characters).
    #[schema(min_length = 1, max_length = 4000)]
    pub message: String,
    /// Optional reply email address explicitly entered by the caller.
    #[schema(max_length = 254)]
    pub contact_email: String,
}

impl fmt::Debug for FeedbackSubmissionRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FeedbackSubmissionRequest")
            .field("category", &self.category)
            .field("summary_len", &self.summary.len())
            .field("message_len", &self.message.len())
            .finish_non_exhaustive()
    }
}

/// Validated feedback payload ready for storage and optional board-form intake forwarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedFeedback {
    /// Category.
    pub category: FeedbackCategory,
    /// Trimmed summary.
    pub summary: String,
    /// Trimmed message.
    pub message: String,
    /// Trimmed optional reply email (empty when omitted).
    pub contact_email: String,
}

impl FeedbackSubmissionRequest {
    /// Validates and trims the feedback request.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field.
    pub fn validate(&self) -> Result<ValidatedFeedback, Refusals> {
        let mut refused = Refusals::new();
        let summary = self.summary.trim();
        if summary.is_empty() {
            refused.refuse("summary", RefusalReason::Required, "summary is required");
        } else if summary.chars().count() > FEEDBACK_SUMMARY_MAX_CHARS {
            refused.refuse(
                "summary",
                RefusalReason::TooLong,
                format!("summary must be at most {FEEDBACK_SUMMARY_MAX_CHARS} characters"),
            );
        } else if summary.chars().any(char::is_control) {
            refused.refuse(
                "summary",
                RefusalReason::InvalidCharacters,
                "summary must not contain control characters",
            );
        }
        let message = self.message.trim();
        if message.is_empty() {
            refused.refuse("message", RefusalReason::Required, "message is required");
        } else if message.chars().count() > FEEDBACK_MESSAGE_MAX_CHARS {
            refused.refuse(
                "message",
                RefusalReason::TooLong,
                format!("message must be at most {FEEDBACK_MESSAGE_MAX_CHARS} characters"),
            );
        } else if message
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
        {
            refused.refuse(
                "message",
                RefusalReason::InvalidCharacters,
                "message must not contain control characters",
            );
        }
        let contact_email = self.contact_email.trim();
        if !contact_email.is_empty() {
            if contact_email.len() > MAXIMUM_EMAIL_BYTES {
                refused.refuse(
                    "contactEmail",
                    RefusalReason::TooLong,
                    format!("contactEmail must be at most {MAXIMUM_EMAIL_BYTES} bytes"),
                );
            } else if !is_email_valid(contact_email) {
                refused.refuse(
                    "contactEmail",
                    RefusalReason::InvalidFormat,
                    "invalid contact email format",
                );
            }
        }
        refused.into_result()?;
        Ok(ValidatedFeedback {
            category: self.category,
            summary: summary.to_owned(),
            message: message.to_owned(),
            contact_email: contact_email.to_owned(),
        })
    }
}

/// Confirmation returned after recording native feedback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackSubmitted {
    /// Recorded submission identifier.
    pub id: String,
    /// When the submission was recorded, in milliseconds since Unix epoch.
    pub created_at: i64,
}

/// One stored feedback entry visible in `/admin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackEntry {
    /// Entry identifier.
    pub id: String,
    /// Submitting user ID, if the account still exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Feedback category.
    pub category: FeedbackCategory,
    /// Short summary.
    pub summary: String,
    /// Detailed message.
    pub message: String,
    /// Optional contact email entered by the submitter.
    pub contact_email: String,
    /// When submitted, in milliseconds since Unix epoch.
    pub created_at: i64,
}

/// Keyset-paginated page of feedback entries, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackPage {
    /// Entries in descending `(createdAt, id)` order.
    pub entries: Vec<FeedbackEntry>,
    /// Cursor identifier to pass as `before` for the next page, if more entries remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_category_round_trips() {
        for cat in [
            FeedbackCategory::Bug,
            FeedbackCategory::Feature,
            FeedbackCategory::Usability,
            FeedbackCategory::Other,
        ] {
            assert_eq!(cat.as_str().parse::<FeedbackCategory>(), Ok(cat));
        }
    }

    #[test]
    fn feedback_validation_enforces_bounds_and_optional_email() {
        let req = FeedbackSubmissionRequest {
            category: FeedbackCategory::Usability,
            summary: "  Trash empty action  ".into(),
            message: "  Works cleanly.\nThanks! ".into(),
            contact_email: String::new(),
        };
        let ok = req.validate().expect("valid feedback");
        assert_eq!(ok.summary, "Trash empty action");
        assert_eq!(ok.contact_email, "");

        let bad_email = FeedbackSubmissionRequest {
            contact_email: "not-an-email".into(),
            ..req
        };
        assert!(bad_email.validate().is_err());
    }
}
