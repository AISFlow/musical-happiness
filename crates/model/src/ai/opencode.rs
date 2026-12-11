//! `OpenCode` provider plan and written-approval wire types.
//!
//! `OpenCode`'s terms restrict its Services to the key holder's internal use unless
//! expressly approved in writing. An organization may choose `opencode` only when it is
//! the operator's own instance organization or holds a written approval recorded by the
//! operator in `/admin`.

use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use crate::operator_reason;
use crate::refusal::{RefusalReason, Refusals};

/// Maximum characters of the short approval reference typed by the operator.
pub const OPENCODE_APPROVAL_REFERENCE_MAX_CHARS: usize = 200;

/// Path suffix appended to `opencode_api_url` for pay-as-you-go (`OpenCode` Zen).
pub const OPENCODE_PAY_AS_YOU_GO_PATH: &str = "/inference/openai/v1";

/// Path suffix appended to `opencode_api_url` for `OpenCode` Go.
pub const OPENCODE_GO_PATH: &str = "/inference/go/openai/v1";

/// Which `OpenCode` billing plan endpoint an organization uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpencodePlan {
    /// Pay-as-you-go (`<opencode_api_url>/inference/openai/v1`).
    #[default]
    PayAsYouGo,
    /// `OpenCode` Go (`<opencode_api_url>/inference/go/openai/v1`).
    Go,
}

impl OpencodePlan {
    /// Wire and database name of this plan.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PayAsYouGo => "pay_as_you_go",
            Self::Go => "go",
        }
    }

    /// Endpoint path suffix appended to `opencode_api_url`.
    #[must_use]
    pub const fn path_suffix(self) -> &'static str {
        match self {
            Self::PayAsYouGo => OPENCODE_PAY_AS_YOU_GO_PATH,
            Self::Go => OPENCODE_GO_PATH,
        }
    }
}

impl fmt::Display for OpencodePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when parsing an unknown `OpenCode` plan name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown OpenCode plan: {0:?}")]
pub struct ParseOpencodePlanError(pub String);

impl FromStr for OpencodePlan {
    type Err = ParseOpencodePlanError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pay_as_you_go" => Ok(Self::PayAsYouGo),
            "go" => Ok(Self::Go),
            other => Err(ParseOpencodePlanError(other.to_owned())),
        }
    }
}

/// A recorded written `OpenCode` approval for one shared organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpencodeApprovalRecord {
    /// Short reference identifying `OpenCode`'s written approval (1–200 characters).
    pub reference: String,
    /// Calendar day the written approval was given (`YYYY-MM-DD`).
    pub approved_on: String,
    /// Optional last calendar day the approval holds (`YYYY-MM-DD`); omitted when open-ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub expires_on: Option<String>,
    /// Operator user ID who last recorded the approval; omitted if that account was erased.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub recorded_by: Option<String>,
    /// When the approval was last recorded, in milliseconds since the Unix epoch.
    pub recorded_at: i64,
    /// Whether this approval holds on the current UTC calendar day.
    pub active: bool,
}

/// Operator view of an organization's `OpenCode` approval state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperatorOpencodeApproval {
    /// Target organization ID.
    pub org_id: String,
    /// Target organization display name.
    pub name: String,
    /// `true` for the instance's own organization, which needs no written approval.
    pub is_instance_org: bool,
    /// `true` when this organization may currently choose and use `OpenCode`.
    pub allowed: bool,
    /// The recorded written approval, if stored (omitted for the instance organization).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub approval: Option<OpencodeApprovalRecord>,
}

/// Request body for recording or updating an organization's `OpenCode` written approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorOpencodeApprovalRequest {
    /// Short reference describing the written approval (1–200 characters).
    #[schema(min_length = 1, max_length = 200)]
    pub reference: String,
    /// Calendar day the approval was given (`YYYY-MM-DD`).
    pub approved_on: String,
    /// Optional last calendar day the approval holds (`YYYY-MM-DD`, on or after `approvedOn`).
    #[serde(default)]
    #[schema(nullable = false)]
    pub expires_on: Option<String>,
    /// Audited operator reason (1–500 characters).
    #[schema(min_length = 1, max_length = 500)]
    pub reason: String,
}

/// Validated approval write ready for the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedOpencodeApproval {
    /// Trimmed reference (1–200 chars).
    pub reference: String,
    /// Parsed `approved_on` date (`YYYY-MM-DD`).
    pub approved_on: String,
    /// Optional parsed `expires_on` date (`YYYY-MM-DD`, `>= approved_on`).
    pub expires_on: Option<String>,
    /// Trimmed operator audit reason (1–500 chars).
    pub reason: String,
}

/// A `YYYY-MM-DD` date PostgreSQL stores as it is: year 1 or later, since year 0 of
/// ISO 8601 is no year of a `date` column (22008).
fn parse_iso_date(raw: &str) -> Option<Date> {
    let trimmed = raw.trim();
    if trimmed.len() != 10 {
        return None;
    }
    trimmed.parse::<Date>().ok().filter(|date| date.year() >= 1)
}

impl OperatorOpencodeApprovalRequest {
    /// Validates `reference`, `approvedOn`, optional `expiresOn`, and `reason`.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid member.
    pub fn validate(&self) -> Result<ValidatedOpencodeApproval, Refusals> {
        let mut refused = Refusals::new();
        let reference = self.reference.trim();
        if reference.is_empty() {
            refused.refuse(
                "reference",
                RefusalReason::Required,
                "reference is required",
            );
        } else if reference.contains('\0') {
            refused.refuse(
                "reference",
                RefusalReason::InvalidCharacters,
                "reference must not contain NUL characters",
            );
        } else if reference.chars().count() > OPENCODE_APPROVAL_REFERENCE_MAX_CHARS {
            refused.refuse(
                "reference",
                RefusalReason::TooLong,
                format!(
                    "reference must be at most {OPENCODE_APPROVAL_REFERENCE_MAX_CHARS} characters"
                ),
            );
        }

        let approved_date = parse_iso_date(&self.approved_on);
        if approved_date.is_none() {
            refused.refuse(
                "approvedOn",
                RefusalReason::InvalidFormat,
                "approvedOn must be a YYYY-MM-DD calendar date",
            );
        }

        let trimmed_expires = self
            .expires_on
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let expires_date = match trimmed_expires {
            Some(raw) => {
                let parsed = parse_iso_date(raw);
                if parsed.is_none() {
                    refused.refuse(
                        "expiresOn",
                        RefusalReason::InvalidFormat,
                        "expiresOn must be a YYYY-MM-DD calendar date",
                    );
                }
                parsed
            }
            None => None,
        };
        if let (Some(start), Some(end)) = (approved_date, expires_date)
            && end < start
        {
            refused.refuse(
                "expiresOn",
                RefusalReason::Invalid,
                "expiresOn must be on or after approvedOn",
            );
        }

        let reason = match operator_reason(&self.reason) {
            Ok(valid) => valid,
            Err(err) => {
                refused.refuse(err.field(), err.reason(), err.to_string());
                String::new()
            }
        };

        refused.into_result()?;
        Ok(ValidatedOpencodeApproval {
            reference: reference.to_owned(),
            approved_on: approved_date.map_or_default(|d| d.to_string()),
            expires_on: expires_date.map(|d| d.to_string()),
            reason,
        })
    }
}
