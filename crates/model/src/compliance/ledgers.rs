//! Who wrote a row of the operator's registers, and what a row of the register of
//! destructions records: the closed sets their `CHECK` constraints hold.

use std::fmt;
use std::ops::Index;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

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
            other => Err(ParseComplianceValueError::new(
                "privacy destruction channel",
                other,
            )),
        }
    }
}

/// Non-PII structured detail object stored on an `operator_audit_log` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct OperatorAuditDetail(pub Value);

impl<'de> Deserialize<'de> for OperatorAuditDetail {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl AsRef<Value> for OperatorAuditDetail {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl AsMut<Value> for OperatorAuditDetail {
    fn as_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl From<Value> for OperatorAuditDetail {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl From<OperatorAuditDetail> for Value {
    fn from(detail: OperatorAuditDetail) -> Self {
        detail.0
    }
}

impl PartialEq<Value> for OperatorAuditDetail {
    fn eq(&self, other: &Value) -> bool {
        self.0 == *other
    }
}

impl PartialEq<OperatorAuditDetail> for Value {
    fn eq(&self, other: &OperatorAuditDetail) -> bool {
        *self == other.0
    }
}

impl Index<&str> for OperatorAuditDetail {
    type Output = Value;

    fn index(&self, index: &str) -> &Self::Output {
        &self.0[index]
    }
}

impl fmt::Display for OperatorAuditDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Non-PII counts and categories stored on a `privacy_destruction_log` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(transparent)]
pub struct DestroyedItems(pub Value);

impl<'de> Deserialize<'de> for DestroyedItems {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self)
    }
}

impl AsRef<Value> for DestroyedItems {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl AsMut<Value> for DestroyedItems {
    fn as_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl From<Value> for DestroyedItems {
    fn from(value: Value) -> Self {
        Self(value)
    }
}

impl From<DestroyedItems> for Value {
    fn from(items: DestroyedItems) -> Self {
        items.0
    }
}

impl PartialEq<Value> for DestroyedItems {
    fn eq(&self, other: &Value) -> bool {
        self.0 == *other
    }
}

impl PartialEq<DestroyedItems> for Value {
    fn eq(&self, other: &DestroyedItems) -> bool {
        *self == other.0
    }
}

impl Index<&str> for DestroyedItems {
    type Output = Value;

    fn index(&self, index: &str) -> &Self::Output {
        &self.0[index]
    }
}

impl fmt::Display for DestroyedItems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
