//! An organization deleted by its own administrators, on the wire: the asking, the wait,
//! and what keeps an organization from being asked; and the policy that its
//! administrators show a passkey for what changes its security.

use serde::{Deserialize, Serialize};

/// How many days an organization waits, out of use, before it is removed for good: the
/// asking is taken back until then.
pub const ORG_DELETION_GRACE_DAYS: i64 = 30;

/// Why an organization cannot be asked to be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrgDeletionRefusal {
    /// It is the server's own organization, whose administrators run the server: it
    /// stays, or whoever administered the next one would.
    ServerOrganization,
    /// It is an account's own space, which goes with the account.
    OwnSpace,
}

/// An asking that waits: when it was made, by whom, and when the organization goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledOrgDeletion {
    /// When it was asked, in milliseconds since the Unix epoch.
    pub requested_at: i64,
    /// When the organization is removed for good, at the earliest, in milliseconds
    /// since the Unix epoch: the hourly housekeeping does it after that.
    pub purge_after: i64,
    /// Who asked; absent once their account is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
}

/// Where an organization stands as to its deletion, for its administrators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OrgDeletion {
    /// The organization's identifier.
    pub org_id: String,
    /// Its name, which the asking types out.
    pub name: String,
    /// The asking that waits; absent while the organization is in use.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<ScheduledOrgDeletion>,
    /// Why it cannot be asked at all; absent where it can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<OrgDeletionRefusal>,
    /// How many days the organization waits ([`ORG_DELETION_GRACE_DAYS`]).
    pub grace_days: i64,
    /// Whether its administrators step up with a passkey alone for this
    /// (`putOrgPasskeyPolicy`).
    pub require_passkey: bool,
}

/// A request to delete an organization: its name, typed out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleOrgDeletionRequest {
    /// The organization's name, as it is (white space around it aside).
    pub organization_name: String,
}

/// Whether an organization's administrators show a passkey for what changes its
/// security: its deletion, the keys of its single sign-on, AI and maps, and this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct OrgPasskeyPolicy {
    /// Whether they do.
    pub required: bool,
    /// Whether the organization's plan lets it be turned on
    /// (`canManageEnterprisePolicies`). Where it does not, a policy turned on before is
    /// kept but asks nothing, and may only be turned off.
    pub can_require: bool,
}

/// A request to turn the passkey policy on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgPasskeyPolicyChange {
    /// Whether to require it.
    pub required: bool,
}
