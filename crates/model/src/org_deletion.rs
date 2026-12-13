//! An organization deleted by its own administrators, on the wire: the asking, the wait,
//! and what keeps an organization from being asked; and the policy that its
//! administrators show a passkey for what changes its security.

use std::fmt;
use std::str::FromStr;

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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgPasskeyPolicyChange {
    /// Whether to require it.
    pub required: bool,
}

/// A shared organization waiting out its scheduled deletion grace window, as listed for
/// the server's operator (`GET /api/v1/operator/organizations/pending-deletions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingOrgDeletion {
    /// The organization's identifier.
    pub org_id: String,
    /// Its name.
    pub name: String,
    /// When its administrator asked to delete it, in milliseconds since the Unix epoch.
    pub requested_at: i64,
    /// When its grace period ends and housekeeping may remove it for good, in
    /// milliseconds since the Unix epoch.
    pub purge_due_at: i64,
    /// Who asked; absent if their account has since been erased.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
}

/// One page of shared organizations waiting to be deleted, ordered soonest to be purged
/// first (`purgeDueAt` ascending, then `orgId` ascending).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingOrgDeletionPage {
    /// Pending organization deletions in ascending `(purgeDueAt, orgId)` order.
    pub entries: Vec<PendingOrgDeletion>,
    /// Cursor to pass as `cursor` for the next page, if more entries remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Exact keyset cursor for [`PendingOrgDeletionPage`]: scheduled `purge_after` timestamp
/// in microseconds since the Unix epoch paired with `org_id` (`<micros>_<orgId>`),
/// preserving sub-millisecond ordering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOrgDeletionCursor {
    /// Scheduled `purge_after` timestamp in microseconds since the Unix epoch.
    pub purge_after_micros: i64,
    /// Organization UUID.
    pub org_id: String,
}

impl PendingOrgDeletionCursor {
    /// Creates a cursor positioned at `(purge_after_micros, org_id)`.
    #[must_use]
    pub const fn new(purge_after_micros: i64, org_id: String) -> Self {
        Self {
            purge_after_micros,
            org_id,
        }
    }
}

impl fmt::Display for PendingOrgDeletionCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}_{}", self.purge_after_micros, self.org_id)
    }
}

/// A cursor value that no page of `operatorListPendingOrgDeletions` produced.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no cursor of pending organization deletions")]
pub struct ParsePendingOrgDeletionCursorError(String);

/// Earliest finite `timestamptz` PostgreSQL holds, in Unix epoch microseconds (Julian day 0).
const EARLIEST_CURSOR_MICROS: i64 = -210_866_803_200_000_000;
/// Latest finite Unix epoch microsecond value (reserves `i64::MAX` for PostgreSQL `infinity`).
const LATEST_CURSOR_MICROS: i64 = i64::MAX - 1;

impl FromStr for PendingOrgDeletionCursor {
    type Err = ParsePendingOrgDeletionCursorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let refused = || ParsePendingOrgDeletionCursorError(text.to_owned());
        let (micros, org_id) = text.split_once('_').ok_or_else(refused)?;
        let purge_after_micros = micros.parse::<i64>().map_err(|_| refused())?;
        if !(EARLIEST_CURSOR_MICROS..=LATEST_CURSOR_MICROS).contains(&purge_after_micros)
            || !crate::is_id(org_id)
        {
            return Err(refused());
        }
        Ok(Self {
            purge_after_micros,
            org_id: org_id.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_org_deletion_cursor_round_trips_and_rejects_malformed() {
        let id = crate::new_id();
        let cursor = PendingOrgDeletionCursor::new(1_765_584_000_654_321, id.clone());
        let encoded = cursor.to_string();
        assert_eq!(encoded.parse::<PendingOrgDeletionCursor>(), Ok(cursor));
        for bad in [
            String::new(),
            "123".to_owned(),
            "abc_00000000-0000-7000-8000-000000000001".to_owned(),
            "123_bad".to_owned(),
            format!("{}_{id}", i64::MAX),
            format!("{}_{id}", i64::MIN),
            format!("{}_{id}", EARLIEST_CURSOR_MICROS - 1),
        ] {
            assert!(bad.parse::<PendingOrgDeletionCursor>().is_err(), "{bad:?}");
        }
    }
}
