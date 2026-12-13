//! Signup valve mode (`open | edu_and_invite | waitlist`) and bounded waitlist capture.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::auth::{MAXIMUM_EMAIL_BYTES, is_email_valid};
use crate::refusal::{RefusalReason, Refusals};

/// Maximum length in Unicode scalar values of a waitlist request `note`.
pub const WAITLIST_NOTE_MAX_CHARS: usize = 500;

/// Maximum length in Unicode scalar values of a waitlist request `language` tag.
pub const WAITLIST_LANGUAGE_MAX_CHARS: usize = 32;

/// Operator-controlled gate governing self-service account registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignupValve {
    /// Standard self-service registration is open.
    #[default]
    Open,
    /// Only verified academic email domains and valid invitations may register.
    EduAndInvite,
    /// Self-service registration is paused; prospective users join the waitlist or use an invitation.
    Waitlist,
}

impl SignupValve {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::EduAndInvite => "edu_and_invite",
            Self::Waitlist => "waitlist",
        }
    }
}

/// Error returned when parsing a [`SignupValve`] fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown signup valve value: {0}")]
pub struct ParseSignupValveError(String);

impl FromStr for SignupValve {
    type Err = ParseSignupValveError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "open" => Ok(Self::Open),
            "edu_and_invite" => Ok(Self::EduAndInvite),
            "waitlist" => Ok(Self::Waitlist),
            other => Err(ParseSignupValveError(other.to_owned())),
        }
    }
}

/// Current instance signup valve configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignupValveState {
    /// Active signup valve mode.
    pub valve: SignupValve,
    /// When the signup valve was last changed, in milliseconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

/// Operator request to update the instance signup valve.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateSignupValveRequest {
    /// Target signup valve mode.
    pub valve: SignupValve,
    /// Mandatory operator reason recorded in `operator_audit_log` (1-500 chars).
    #[schema(min_length = 1, max_length = 500)]
    pub reason: String,
}

/// Unauthenticated request to join the signup waitlist with PIPA consent.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinWaitlistRequest {
    /// Contact email address (at most 254 bytes).
    #[schema(max_length = 254)]
    pub email: String,
    /// Optional affiliation or short note (at most 500 characters).
    #[schema(max_length = 500)]
    pub note: String,
    /// Optional UI language tag (at most 32 characters).
    #[schema(max_length = 32)]
    pub language: String,
    /// Explicit PIPA notice consent required to record the email address.
    pub accepted_privacy: bool,
}

impl fmt::Debug for JoinWaitlistRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JoinWaitlistRequest")
            .field("language", &self.language)
            .field("accepted_privacy", &self.accepted_privacy)
            .finish_non_exhaustive()
    }
}

/// Validated waitlist submission ready for persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedWaitlist {
    /// Trimmed email address.
    pub email: String,
    /// Trimmed note.
    pub note: String,
    /// Trimmed language tag.
    pub language: String,
}

impl JoinWaitlistRequest {
    /// Validates and trims the waitlist request.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field.
    pub fn validate(&self) -> Result<ValidatedWaitlist, Refusals> {
        let mut refused = Refusals::new();
        let email = self.email.trim();
        if email.is_empty() {
            refused.refuse("email", RefusalReason::Required, "email is required");
        } else if email.len() > MAXIMUM_EMAIL_BYTES {
            refused.refuse(
                "email",
                RefusalReason::TooLong,
                format!("email must be at most {MAXIMUM_EMAIL_BYTES} bytes"),
            );
        } else if !is_email_valid(email) {
            refused.refuse(
                "email",
                RefusalReason::InvalidFormat,
                "invalid email format",
            );
        }
        let note = self.note.trim();
        if note.chars().count() > WAITLIST_NOTE_MAX_CHARS {
            refused.refuse(
                "note",
                RefusalReason::TooLong,
                format!("note must be at most {WAITLIST_NOTE_MAX_CHARS} characters"),
            );
        } else if note.chars().any(|c| c.is_control() && c != '\n') {
            refused.refuse(
                "note",
                RefusalReason::InvalidCharacters,
                "note must not contain control characters",
            );
        }
        let language = self.language.trim();
        if language.chars().count() > WAITLIST_LANGUAGE_MAX_CHARS {
            refused.refuse(
                "language",
                RefusalReason::TooLong,
                format!("language must be at most {WAITLIST_LANGUAGE_MAX_CHARS} characters"),
            );
        } else if language.chars().any(char::is_control) {
            refused.refuse(
                "language",
                RefusalReason::InvalidCharacters,
                "language must not contain control characters",
            );
        }
        if !self.accepted_privacy {
            refused.refuse(
                "acceptedPrivacy",
                RefusalReason::Required,
                "consent to waitlist personal data processing is required",
            );
        }
        refused.into_result()?;
        Ok(ValidatedWaitlist {
            email: email.to_owned(),
            note: note.to_owned(),
            language: language.to_owned(),
        })
    }
}

/// Generic acknowledgement returned by `POST /api/v1/waitlist` without revealing
/// whether the address was already recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitlistJoined {
    /// Constant status word (`"recorded"`).
    pub status: String,
}

/// One waitlist entry shown in `/admin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitlistEntry {
    /// Entry identifier.
    pub id: String,
    /// Submitted email address.
    pub email: String,
    /// Optional short note supplied by the requester.
    pub note: String,
    /// UI language tag supplied by the requester.
    pub language: String,
    /// When the requester consented to PIPA waitlist notice, in milliseconds since Unix epoch.
    pub pipa_consented_at: i64,
    /// When the entry was created, in milliseconds since Unix epoch.
    pub created_at: i64,
}

/// Keyset-paginated page of waitlist entries, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitlistPage {
    /// Entries in descending `(createdAt, id)` order.
    pub entries: Vec<WaitlistEntry>,
    /// Total waitlist rows currently stored.
    pub total: i64,
    /// Cursor identifier to pass as `before` for the next page, if more entries remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signup_valve_round_trips() {
        for valve in [
            SignupValve::Open,
            SignupValve::EduAndInvite,
            SignupValve::Waitlist,
        ] {
            assert_eq!(valve.as_str().parse::<SignupValve>(), Ok(valve));
        }
        assert!("bogus".parse::<SignupValve>().is_err());
    }

    #[test]
    fn waitlist_validation_checks_bounds_and_consent() {
        let req = JoinWaitlistRequest {
            email: "  alice@example.com  ".into(),
            note: "  Lab team  ".into(),
            language: "ko".into(),
            accepted_privacy: true,
        };
        let valid = req.validate().expect("valid request");
        assert_eq!(valid.email, "alice@example.com");
        assert_eq!(valid.note, "Lab team");

        let no_consent = JoinWaitlistRequest {
            accepted_privacy: false,
            ..req
        };
        assert!(no_consent.validate().is_err());
    }
}
