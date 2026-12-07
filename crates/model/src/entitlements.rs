//! What an organization's plan lets it use: the tiers, the capabilities each grants,
//! and the entitlements an organization resolves to.
//!
//! A tier's values are data (the table `entitlement_tiers`); an organization has one
//! tier and, for each capability, an override that takes the tier's value's place.
//! Code reads one resolved [`Entitlements`] and asks it, never the tier: the tier is
//! matched or compared only in this module and in the store's `entitlements` (a guard of
//! `cargo xtask check`).
//!
//! What the server's configuration allows (`max_file_bytes`, `max_org_storage_bytes`)
//! bounds every organization whatever its plan, and is checked first, apart: a plan
//! never lifts it, and its refusal stays the server's (413). What is resolved here is
//! the plan's own bound, whose refusal is `403 plan_limit` naming the capability.

mod period;
mod wire;

pub use period::{ParsePeriodError, PeriodYm};
pub use wire::{
    EntitlementGrant, EntitlementGrantRequest, EntitlementOverrides, EntitlementsView,
    GRANT_REASON_LONGEST, InvalidGrant, OperatorOrgEntitlements, OrgUsage, TierEntitlements,
    UsageMeters,
};

use crate::OrgKind;

/// A plan an organization is on. What each grants is the table `entitlement_tiers`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// What every organization starts on.
    Free,
    /// For schools.
    Edu,
    /// For teams.
    Team,
    /// For large organizations; its numbers are defaults that an override raises.
    Enterprise,
}

/// A word that names no tier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no tier is called {0:?}")]
pub struct ParseTierError(String);

words!(
    Tier,
    ParseTierError,
    Free => "free",
    Edu => "edu",
    Team => "team",
    Enterprise => "enterprise",
);

impl Tier {
    /// Whether an organization on this tier may self-verify an academic address to
    /// upgrade to EDU. Only FREE organizations may: EDU never replaces TEAM or ENTERPRISE.
    #[must_use]
    pub const fn can_self_verify_edu(self) -> bool {
        matches!(self, Self::Free)
    }
}

/// What a plan grants: a number of something, or a thing it lets an organization do.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Members of the organization.
    MaxMembers,
    /// Bytes of files stored across the organization.
    MaxStorageBytes,
    /// Bytes of one file.
    MaxFileBytes,
    /// Cards the organization's forms take in a calendar month (UTC).
    FormSubmissionsPerMonth,
    /// Messages of its workspaces' mail in a calendar month (UTC): invitations, due
    /// reminders.
    WorkspaceMailPerMonth,
    /// It may take only sessions made through its provider (`sso_required`).
    CanRequireSso,
    /// Personal API tokens one member has that reach its workspaces.
    MaxApiTokensPerMember,
    /// Webhooks of the organization.
    MaxOrgWebhooks,
    /// It may hide the "Powered by fvoci" badge on public intake forms.
    CanHideFormBadge,
    /// Its administrators may export the organization audit log as JSON Lines.
    CanExportAuditLog,
    /// Its members may edit and save Hangul (`.hwp`, `.hwpx`) documents in the web studio.
    CanEditHwpStudio,
}

/// A word that names no capability.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no capability is called {0:?}")]
pub struct ParseCapabilityError(String);

words!(
    Capability,
    ParseCapabilityError,
    MaxMembers => "max_members",
    MaxStorageBytes => "max_storage_bytes",
    MaxFileBytes => "max_file_bytes",
    FormSubmissionsPerMonth => "form_submissions_per_month",
    WorkspaceMailPerMonth => "workspace_mail_per_month",
    CanRequireSso => "can_require_sso",
    MaxApiTokensPerMember => "max_api_tokens_per_member",
    MaxOrgWebhooks => "max_org_webhooks",
    CanHideFormBadge => "can_hide_form_badge",
    CanExportAuditLog => "can_export_audit_log",
    CanEditHwpStudio => "can_edit_hwp_studio",
);

/// How many of something a plan allows: a number, or no limit. A tier keeps no limit
/// as NULL; an override, whose NULL means the tier's value, is a number alone
/// ([`EntitlementOverrides`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limit {
    /// As many as there are.
    Unlimited,
    /// No more than this.
    AtMost(u64),
}

impl Limit {
    /// The limit kept as `value`: none for NULL.
    #[must_use]
    pub fn of(value: Option<u64>) -> Self {
        value.map_or(Self::Unlimited, Self::AtMost)
    }

    /// The number, or `None` for no limit: what the API and the store write.
    #[must_use]
    pub const fn get(self) -> Option<u64> {
        match self {
            Self::Unlimited => None,
            Self::AtMost(count) => Some(count),
        }
    }

    /// Whether `count` is within the limit: as many as it allows and no more.
    #[must_use]
    pub const fn admits(self, count: u64) -> bool {
        match self {
            Self::Unlimited => true,
            Self::AtMost(most) => count <= most,
        }
    }

    /// The tighter of this and `other`.
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unlimited, limit) | (limit, Self::Unlimited) => limit,
            (Self::AtMost(one), Self::AtMost(two)) => Self::AtMost(one.min(two)),
        }
    }
}

/// Whether the plans count at all: a server that sells none runs with them off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EntitlementMode {
    /// Every organization may do everything, and only the server's configuration
    /// bounds it (a server run by its own organization).
    #[default]
    Off,
    /// Every organization is bounded by its plan (the service).
    On,
}

/// A word that names no mode of the plans.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no mode of the entitlements is called {0:?} (off or on)")]
pub struct ParseEntitlementModeError(String);

words!(
    EntitlementMode,
    ParseEntitlementModeError,
    Off => "off",
    On => "on",
);

/// What a plan lets an organization use, every capability resolved.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each capability flag is an independent boolean entitlement"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entitlements {
    /// [`Capability::MaxMembers`].
    pub max_members: Limit,
    /// [`Capability::MaxStorageBytes`].
    pub max_storage_bytes: Limit,
    /// [`Capability::MaxFileBytes`].
    pub max_file_bytes: Limit,
    /// [`Capability::FormSubmissionsPerMonth`].
    pub form_submissions_per_month: Limit,
    /// [`Capability::WorkspaceMailPerMonth`].
    pub workspace_mail_per_month: Limit,
    /// [`Capability::CanRequireSso`].
    pub can_require_sso: bool,
    /// [`Capability::MaxApiTokensPerMember`].
    pub max_api_tokens_per_member: Limit,
    /// [`Capability::MaxOrgWebhooks`].
    pub max_org_webhooks: Limit,
    /// [`Capability::CanHideFormBadge`].
    pub can_hide_form_badge: bool,
    /// [`Capability::CanExportAuditLog`].
    pub can_export_audit_log: bool,
    /// [`Capability::CanEditHwpStudio`].
    pub can_edit_hwp_studio: bool,
}

impl Entitlements {
    /// Everything, without limit: every organization's with the plans off.
    pub const UNLIMITED: Self = Self {
        max_members: Limit::Unlimited,
        max_storage_bytes: Limit::Unlimited,
        max_file_bytes: Limit::Unlimited,
        form_submissions_per_month: Limit::Unlimited,
        workspace_mail_per_month: Limit::Unlimited,
        can_require_sso: true,
        max_api_tokens_per_member: Limit::Unlimited,
        max_org_webhooks: Limit::Unlimited,
        can_hide_form_badge: true,
        can_export_audit_log: true,
        can_edit_hwp_studio: true,
    };

    /// What an organization of `kind` on a tier whose values are `tier`, with
    /// `overrides`, may use under `mode`.
    ///
    /// - Off: everything ([`Entitlements::UNLIMITED`]).
    /// - A shared organization: each override takes its tier's value's place, raising
    ///   it as well as lowering it; the server's configuration bounds the result apart.
    /// - A space (`personal`): the storage and the size of a file of its tier, which is
    ///   FREE for every space, and nothing else bounded; overrides do not reach it.
    #[must_use]
    pub fn resolve(
        mode: EntitlementMode,
        kind: OrgKind,
        tier: &Self,
        overrides: &EntitlementOverrides,
    ) -> Self {
        match (mode, kind) {
            (EntitlementMode::Off, _) => Self::UNLIMITED,
            (EntitlementMode::On, OrgKind::Personal) => Self {
                max_storage_bytes: tier.max_storage_bytes,
                max_file_bytes: tier.max_file_bytes,
                ..Self::UNLIMITED
            },
            (EntitlementMode::On, OrgKind::Shared) => overrides.over(tier),
        }
    }

    /// These entitlements as the organization is bounded in all: the storage and the
    /// size of a file no larger than the server takes, `ceilings`.
    #[must_use]
    pub fn within(self, ceilings: Ceilings) -> Self {
        Self {
            max_storage_bytes: self
                .max_storage_bytes
                .min(Limit::AtMost(ceilings.max_storage_bytes)),
            max_file_bytes: self
                .max_file_bytes
                .min(Limit::AtMost(ceilings.max_file_bytes)),
            ..self
        }
    }
}

/// What the server's configuration lets any organization use, whatever its plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ceilings {
    /// `max_file_bytes`.
    pub max_file_bytes: u64,
    /// `max_org_storage_bytes`.
    pub max_storage_bytes: u64,
}

/// The cards a form takes in a month past its cap, so that whoever answers last does not
/// lose what they wrote: a tenth of the cap, rounded down.
#[must_use]
pub const fn form_grace(cap: u64) -> u64 {
    cap / 10
}

#[cfg(test)]
mod tests;
