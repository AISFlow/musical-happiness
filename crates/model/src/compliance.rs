//! Compliance and operator administration wire types (Korean PIPA legal registers,
//! subject rights packages, consent records, and operator actions).

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::auth::AuthParamError;
use crate::refusal::RefusalReason;

mod ledgers;
mod operator;
pub use ledgers::{
    DestroyedItems, OperatorAuditChannel, OperatorAuditDetail, PrivacyDestructionChannel,
    PrivacyDestructionKind,
};
pub use operator::{
    AdminPrivilegeEntry, AdminPrivilegePage, OperatorAuditEntry, OperatorAuditInspectRequest,
    OperatorAuditInspectResult, OperatorAuditPage, OperatorOverview, OperatorPolicies,
    OperatorPoliciesRequest, OperatorReasonRequest, OperatorSuspensionRequest,
    OperatorSuspensionResult, OperatorUserOrganization, OperatorUserSearchRequest,
    OperatorUserSearchResponse, OperatorUserSummary, PrivacyDestructionEntry,
    PrivacyDestructionPage,
};

/// Maximum length in Unicode scalar values of an operator action `reason`.
pub const OPERATOR_REASON_MAX_CHARS: usize = 500;

/// Maximum length in Unicode scalar values of an operator audit inspection `note`.
pub const OPERATOR_NOTE_MAX_CHARS: usize = 500;

/// Maximum length in Unicode scalar values of a policy version (`termsVersion` / `privacyVersion`).
pub const POLICY_VERSION_MAX_CHARS: usize = 64;

/// Maximum length in Unicode scalar values of an operator user search query.
pub const OPERATOR_SEARCH_QUERY_MAX_CHARS: usize = 254;

/// Default page size for legal register listings.
pub const OPERATOR_REGISTER_DEFAULT_LIMIT: u32 = 50;

/// Maximum page size for legal register listings.
pub const OPERATOR_REGISTER_MAX_LIMIT: u32 = 200;

/// Maximum results returned by an operator user search.
pub const OPERATOR_SEARCH_MAX_RESULTS: u32 = 50;

/// Trims and checks an operator `reason`: 1 to [`OPERATOR_REASON_MAX_CHARS`], no control chars.
///
/// # Errors
///
/// Returns [`AuthParamError`] when blank, too long, or containing control characters.
pub fn operator_reason(raw: &str) -> Result<String, AuthParamError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AuthParamError::new(
            "reason",
            RefusalReason::Required,
            "reason is required",
        ));
    }
    if trimmed.chars().count() > OPERATOR_REASON_MAX_CHARS {
        return Err(AuthParamError::new(
            "reason",
            RefusalReason::TooLong,
            format!("reason must be at most {OPERATOR_REASON_MAX_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AuthParamError::new(
            "reason",
            RefusalReason::InvalidCharacters,
            "reason must not contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Trims and checks an inspection `note`: at most [`OPERATOR_NOTE_MAX_CHARS`], no control chars.
///
/// # Errors
///
/// Returns [`AuthParamError`] when too long or containing control characters.
pub fn operator_note(raw: &str) -> Result<String, AuthParamError> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > OPERATOR_NOTE_MAX_CHARS {
        return Err(AuthParamError::new(
            "note",
            RefusalReason::TooLong,
            format!("note must be at most {OPERATOR_NOTE_MAX_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AuthParamError::new(
            "note",
            RefusalReason::InvalidCharacters,
            "note must not contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates a policy version string (`termsVersion` or `privacyVersion`): trimmed, at
/// most [`POLICY_VERSION_MAX_CHARS`] characters, and free of control characters. Empty
/// clears the active policy version.
///
/// # Errors
///
/// Returns an [`AuthParamError`] for `field` when too long or containing control
/// characters.
pub fn policy_version(field: &'static str, raw: &str) -> Result<String, AuthParamError> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > POLICY_VERSION_MAX_CHARS {
        return Err(AuthParamError::new(
            field,
            RefusalReason::TooLong,
            format!("{field} must be at most {POLICY_VERSION_MAX_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AuthParamError::new(
            field,
            RefusalReason::InvalidCharacters,
            format!("{field} must not contain control characters"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates an operator user search query: trimmed non-empty, at most
/// [`OPERATOR_SEARCH_QUERY_MAX_CHARS`] characters, and free of control characters.
///
/// # Errors
///
/// Returns an [`AuthParamError`] for `query` when blank, too long, or containing control
/// characters.
pub fn operator_search_query(raw: &str) -> Result<String, AuthParamError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AuthParamError::new(
            "query",
            RefusalReason::Required,
            "query is required",
        ));
    }
    if trimmed.chars().count() > OPERATOR_SEARCH_QUERY_MAX_CHARS {
        return Err(AuthParamError::new(
            "query",
            RefusalReason::TooLong,
            format!("query must be at most {OPERATOR_SEARCH_QUERY_MAX_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AuthParamError::new(
            "query",
            RefusalReason::InvalidCharacters,
            "query must not contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Error returned when parsing a compliance enum value from storage or input fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {kind} value: {value}")]
pub struct ParseComplianceValueError {
    kind: &'static str,
    value: String,
}

impl ParseComplianceValueError {
    pub(crate) fn new(kind: &'static str, value: &str) -> Self {
        Self {
            kind,
            value: value.to_owned(),
        }
    }
}

/// How a user's consent record was collected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConsentSource {
    /// Collected during self-registration.
    Signup,
    /// Collected when creating an account while accepting an invitation.
    InviteAccept,
    /// Collected through explicit re-consent (`POST /users/me/consent`).
    Reconsent,
}

impl ConsentSource {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Signup => "signup",
            Self::InviteAccept => "invite_accept",
            Self::Reconsent => "reconsent",
        }
    }
}

impl FromStr for ConsentSource {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "signup" => Ok(Self::Signup),
            "invite_accept" => Ok(Self::InviteAccept),
            "reconsent" => Ok(Self::Reconsent),
            other => Err(ParseComplianceValueError::new("consent source", other)),
        }
    }
}

/// Outcome of an operator action recorded in `operator_audit_log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperatorAuditOutcome {
    /// The operation completed successfully.
    Succeeded,
    /// The operation was refused by authorization, validation, or policy checks.
    Refused,
    /// The operation failed due to an internal or dependency error.
    Failed,
}

impl OperatorAuditOutcome {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for OperatorAuditOutcome {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "succeeded" => Ok(Self::Succeeded),
            "refused" => Ok(Self::Refused),
            "failed" => Ok(Self::Failed),
            other => Err(ParseComplianceValueError::new(
                "operator audit outcome",
                other,
            )),
        }
    }
}

/// Channel through which instance administrator privileges were granted or revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdminPrivilegeChannel {
    /// First-user instance bootstrap.
    Bootstrap,
    /// Instance administrator web API (`PUT /users/{userId}/admin`).
    WebAdmin,
    /// Local Unix administration socket (`make_admin`).
    UnixSocket,
    /// Automatic privilege revocation during administrator account erasure.
    Erasure,
}

impl AdminPrivilegeChannel {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::WebAdmin => "web_admin",
            Self::UnixSocket => "unix_socket",
            Self::Erasure => "erasure",
        }
    }
}

impl FromStr for AdminPrivilegeChannel {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "bootstrap" => Ok(Self::Bootstrap),
            "web_admin" => Ok(Self::WebAdmin),
            "unix_socket" => Ok(Self::UnixSocket),
            "erasure" => Ok(Self::Erasure),
            other => Err(ParseComplianceValueError::new(
                "admin privilege channel",
                other,
            )),
        }
    }
}

/// Request to record re-consent to the currently active terms of service and privacy policy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ReconsentRequest {
    /// Whether the user agrees to the currently active terms of service.
    pub accepted_terms: bool,
    /// Whether the user agrees to the currently active privacy policy.
    pub accepted_privacy: bool,
    /// Whether the user confirms being at least 14 years old.
    pub confirmed_age: bool,
}

/// A recorded consent event in `user_consent_log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConsentRecord {
    /// Identifier of the consent record.
    pub id: String,
    /// Terms of service version accepted at the time; empty if unversioned.
    pub terms_version: String,
    /// Privacy policy version accepted at the time; empty if unversioned.
    pub privacy_version: String,
    /// Whether the 14+ age confirmation was recorded.
    pub age_confirmed: bool,
    /// How the consent was collected.
    pub source: ConsentSource,
    /// When the consent was recorded, in milliseconds since the Unix epoch.
    pub created_at: i64,
}

#[cfg(test)]
mod tests;
