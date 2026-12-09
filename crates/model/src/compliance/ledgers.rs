//! Who wrote a row of the operator's registers, and what a row of the register of
//! destructions records: the closed sets their `CHECK` constraints hold.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::ParseComplianceValueError;

/// Channel through which an action recorded in `operator_audit_log` was invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperatorAuditChannel {
    /// Authenticated administrator over `/api/v1/operator/*` with a recent step-up.
    WebAdmin,
    /// Local Unix administration socket command.
    UnixSocket,
    /// An organization's own administrator, over the organization's routes, with a
    /// recent step-up: asking for its deletion, or taking that back. Recorded here so
    /// that the server's operator sees what is to go.
    OrgAdmin,
    /// The housekeeping, when an organization's wait to be deleted runs out.
    Housekeeping,
}

impl OperatorAuditChannel {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebAdmin => "web_admin",
            Self::UnixSocket => "unix_socket",
            Self::OrgAdmin => "org_admin",
            Self::Housekeeping => "housekeeping",
        }
    }
}

impl FromStr for OperatorAuditChannel {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "web_admin" => Ok(Self::WebAdmin),
            "unix_socket" => Ok(Self::UnixSocket),
            "org_admin" => Ok(Self::OrgAdmin),
            "housekeeping" => Ok(Self::Housekeeping),
            other => Err(ParseComplianceValueError::new(
                "operator audit channel",
                other,
            )),
        }
    }
}

/// Kind of personal data destruction event recorded in `privacy_destruction_log`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyDestructionKind {
    /// Scheduled erasure after the 30-day account deletion grace period expired.
    AccountErasedGrace,
    /// Immediate account erasure triggered by an operator.
    AccountErasedOperator,
    /// Immediate self-service statutory PIPA account erasure.
    AccountErasedSelf,
    /// Immediate organization hard-purge triggered by an organization administrator.
    OrganizationErased,
    /// Waitlist email erasure triggered by an operator under PIPA.
    WaitlistErased,
    /// Cleanup of an unconfirmed registration whose expiration passed.
    ExpiredSignupPurged,
    /// An organization removed for good after the 30-day wait its administrator asked
    /// for ran out.
    OrgPurgedGrace,
    /// An organization that waited to be deleted, removed for good at once on the
    /// operator's word.
    OrgPurgedOperator,
}

impl PrivacyDestructionKind {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccountErasedGrace => "account_erased_grace",
            Self::AccountErasedOperator => "account_erased_operator",
            Self::AccountErasedSelf => "account_erased_self",
            Self::OrganizationErased => "organization_erased",
            Self::WaitlistErased => "waitlist_erased",
            Self::ExpiredSignupPurged => "expired_signup_purged",
            Self::OrgPurgedGrace => "org_purged_grace",
            Self::OrgPurgedOperator => "org_purged_operator",
        }
    }
}

impl FromStr for PrivacyDestructionKind {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "account_erased_grace" => Ok(Self::AccountErasedGrace),
            "account_erased_operator" => Ok(Self::AccountErasedOperator),
            "account_erased_self" => Ok(Self::AccountErasedSelf),
            "organization_erased" => Ok(Self::OrganizationErased),
            "waitlist_erased" => Ok(Self::WaitlistErased),
            "expired_signup_purged" => Ok(Self::ExpiredSignupPurged),
            "org_purged_grace" => Ok(Self::OrgPurgedGrace),
            "org_purged_operator" => Ok(Self::OrgPurgedOperator),
            other => Err(ParseComplianceValueError::new(
                "privacy destruction kind",
                other,
            )),
        }
    }
}

/// Channel through which a personal data destruction event occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyDestructionChannel {
    /// Automated background housekeeping.
    Housekeeping,
    /// SaaS operator web API.
    WebAdmin,
    /// Local Unix administration socket.
    UnixSocket,
    /// Self-service data subject request.
    SelfService,
    /// Organization administrator hard-purge request.
    OrgAdmin,
}

impl PrivacyDestructionChannel {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Housekeeping => "housekeeping",
            Self::WebAdmin => "web_admin",
            Self::UnixSocket => "unix_socket",
            Self::SelfService => "self_service",
            Self::OrgAdmin => "org_admin",
        }
    }
}

impl FromStr for PrivacyDestructionChannel {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "housekeeping" => Ok(Self::Housekeeping),
            "web_admin" => Ok(Self::WebAdmin),
            "unix_socket" => Ok(Self::UnixSocket),
            "self_service" => Ok(Self::SelfService),
            "org_admin" => Ok(Self::OrgAdmin),
            other => Err(ParseComplianceValueError::new(
                "privacy destruction channel",
                other,
            )),
        }
    }
}
