//! What an organization's plan lets it use: the 6 capability tiers, the orthogonal
//! billing mode (`flat` | `per_seat`), the capabilities each grants, and the entitlements
//! an organization resolves to.
//!
//! A tier's values are data (the table `entitlement_tiers`); an organization has one
//! tier, one billing mode (with `licensed_seats` when `per_seat`), and, for each
//! capability, an override that takes the tier's value's place. Code reads one resolved
//! [`Entitlements`] and asks it, never the tier: the tier is matched or compared only in
//! this module and in the store's `entitlements` (a guard of `cargo xtask check`).
//!
//! What the server's configuration allows (`max_file_bytes`, `max_org_storage_bytes`)
//! bounds every organization whatever its plan, and is checked first, apart: a plan
//! never lifts it, and its refusal stays the server's (413). What is resolved here is
//! the plan's own bound, whose refusal is `403 plan_limit` naming the capability.

mod billing;
mod grant;
mod period;
mod wire;

pub use billing::{
    BillingMode, BillingSelection, InvalidBillingSelection, ParseBillingModeError, PerSeatScaling,
};
pub use grant::{
    EntitlementGrant, EntitlementGrantRequest, GRANT_REASON_LONGEST, InvalidGrant,
    OperatorOrgEntitlements,
};
pub use period::{ParsePeriodError, PeriodYm};
pub use wire::{EntitlementOverrides, EntitlementsView, OrgUsage, TierEntitlements, UsageMeters};

use crate::OrgKind;

/// A plan an organization is on. What each grants is the table `entitlement_tiers`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// What every organization starts on.
    Free,
    /// Academic self-verified free tier.
    Edu,
    /// Paid academic / research lab tier (`flat` or `per_seat` up to 6 seats).
    EduPro,
    /// Paid team tier (`flat` or `per_seat` up to 4 seats).
    Team,
    /// Paid pro team tier with SSO & audit export (`flat` or `per_seat` up to 5 seats).
    TeamPro,
    /// Enterprise tier with multi-IdP & private policies; defaults raised via overrides.
    Enterprise,
}

/// Alias for [`Tier`] used by domain code naming an organization's capability tier.
pub type OrgTier = Tier;

/// Alias for [`Entitlements`] naming a resolved organization entitlement set.
pub type OrgEntitlements = Entitlements;

/// A word that names no tier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no tier is called {0:?}")]
pub struct ParseTierError(String);

words!(
    Tier,
    ParseTierError,
    Free => "free",
    Edu => "edu",
    EduPro => "edu_pro",
    Team => "team",
    TeamPro => "team_pro",
    Enterprise => "enterprise",
);

impl Tier {
    /// Whether an organization on this tier may self-verify an academic address to
    /// upgrade to EDU. Only FREE organizations may: EDU never replaces `EDU_PRO`, TEAM,
    /// `TEAM_PRO`, or ENTERPRISE.
    #[must_use]
    pub const fn can_self_verify_edu(self) -> bool {
        matches!(self, Self::Free)
    }

    /// Whether this tier supports orthogonal `per_seat` billing (`edu_pro`, `team`, `team_pro`).
    #[must_use]
    pub const fn supports_per_seat(self) -> bool {
        matches!(self, Self::EduPro | Self::Team | Self::TeamPro)
    }

    /// Default break-even seat count at or above which `per_seat` snaps to `flat`
    /// (mirrored by `entitlement_tiers.per_seat_break_even_seats`).
    #[must_use]
    pub const fn per_seat_break_even_seats(self) -> Option<u32> {
        match self {
            Self::EduPro => Some(7),
            Self::Team => Some(5),
            Self::TeamPro => Some(6),
            Self::Free | Self::Edu | Self::Enterprise => None,
        }
    }

    /// Whether an operator may mark an organization on this tier as an alpha early adopter.
    #[must_use]
    pub const fn allows_alpha_early_adopter(self) -> bool {
        matches!(self, Self::EduPro | Self::Team | Self::TeamPro)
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
    /// It may take only sessions made through its provider (`sso_required`) and claim SSO domains.
    CanRequireSso,
    /// Personal API tokens one member has that reach its workspaces.
    MaxApiTokensPerMember,
    /// Webhooks of the organization.
    MaxOrgWebhooks,
    /// It may hide the "Powered by fvoci" badge on public intake forms.
    CanHideFormBadge,
    /// Its administrators may export the organization audit log as JSON Lines.
    CanExportAuditLog,
    /// Days deleted items stay in the trash (`NULL` = indefinite).
    TrashRetentionDays,
    /// It may index embeddings using its own provider key (BYOK).
    CanUseByokEmbeddings,
    /// It may use platform-hosted embeddings.
    CanUseHostedEmbeddings,
    /// It may enforce private / on-prem embedding policies.
    CanEnforcePrivateEmbeddings,
    /// It may index HWP/HWPX documents for RAG.
    CanUseHwpRag,
    /// It may edit documents in HWP Studio.
    CanEditHwpStudio,
    /// It may ingest academic papers by DOI / arXiv identifier.
    CanIngestDoiArxiv,
    /// It may use FSRS spaced-repetition scheduling.
    CanUseFsrs,
    /// It may seal immutable document revisions.
    CanSealRevisions,
    /// It may create and enable board automation rules.
    CanUseBoardAutomations,
    /// It may create and test organization webhook endpoints.
    CanUseOrgWebhooks,
    /// It may configure multi-IdP OIDC migrations and enterprise security policies.
    CanManageEnterprisePolicies,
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
    TrashRetentionDays => "trash_retention_days",
    CanUseByokEmbeddings => "can_use_byok_embeddings",
    CanUseHostedEmbeddings => "can_use_hosted_embeddings",
    CanEnforcePrivateEmbeddings => "can_enforce_private_embeddings",
    CanUseHwpRag => "can_use_hwp_rag",
    CanEditHwpStudio => "can_edit_hwp_studio",
    CanIngestDoiArxiv => "can_ingest_doi_arxiv",
    CanUseFsrs => "can_use_fsrs",
    CanSealRevisions => "can_seal_revisions",
    CanUseBoardAutomations => "can_use_board_automations",
    CanUseOrgWebhooks => "can_use_org_webhooks",
    CanManageEnterprisePolicies => "can_manage_enterprise_policies",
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
    reason = "resolved capability flags for every entitlement tier"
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
    /// [`Capability::TrashRetentionDays`] (`None` = indefinite).
    pub trash_retention_days: Option<u32>,
    /// [`Capability::CanUseByokEmbeddings`].
    pub can_use_byok_embeddings: bool,
    /// [`Capability::CanUseHostedEmbeddings`].
    pub can_use_hosted_embeddings: bool,
    /// [`Capability::CanEnforcePrivateEmbeddings`].
    pub can_enforce_private_embeddings: bool,
    /// [`Capability::CanUseHwpRag`].
    pub can_use_hwp_rag: bool,
    /// [`Capability::CanEditHwpStudio`].
    pub can_edit_hwp_studio: bool,
    /// [`Capability::CanIngestDoiArxiv`].
    pub can_ingest_doi_arxiv: bool,
    /// [`Capability::CanUseFsrs`].
    pub can_use_fsrs: bool,
    /// [`Capability::CanSealRevisions`].
    pub can_seal_revisions: bool,
    /// [`Capability::CanUseBoardAutomations`].
    pub can_use_board_automations: bool,
    /// [`Capability::CanUseOrgWebhooks`].
    pub can_use_org_webhooks: bool,
    /// [`Capability::CanManageEnterprisePolicies`].
    pub can_manage_enterprise_policies: bool,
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
        trash_retention_days: None,
        can_use_byok_embeddings: true,
        can_use_hosted_embeddings: true,
        can_enforce_private_embeddings: true,
        can_use_hwp_rag: true,
        can_edit_hwp_studio: true,
        can_ingest_doi_arxiv: true,
        can_use_fsrs: true,
        can_seal_revisions: true,
        can_use_board_automations: true,
        can_use_org_webhooks: true,
        can_manage_enterprise_policies: true,
    };

    /// Scales this tier's flat pools by `billing` using `per_seat` scaling, leaving
    /// every boolean capability untouched (strict capability separation).
    #[must_use]
    pub fn for_billing(self, billing: BillingSelection, per_seat: Option<PerSeatScaling>) -> Self {
        let (BillingMode::PerSeat, Some(seats), Some(scaling)) =
            (billing.billing_mode, billing.licensed_seats, per_seat)
        else {
            return self;
        };
        if seats == 0 || seats >= scaling.break_even_seats {
            return self;
        }
        let seats_u64 = u64::from(seats);
        let scale = |per: u64, flat: Limit| Limit::AtMost(per.saturating_mul(seats_u64)).min(flat);
        Self {
            max_members: Limit::AtMost(seats_u64),
            max_storage_bytes: scale(scaling.storage_bytes, self.max_storage_bytes),
            workspace_mail_per_month: scale(scaling.mail_per_month, self.workspace_mail_per_month),
            form_submissions_per_month: scale(
                scaling.forms_per_month,
                self.form_submissions_per_month,
            ),
            ..self
        }
    }

    /// What an organization of `kind` on a tier whose flat values are `tier`, billed as
    /// `billing` with `per_seat` scaling and `overrides`, may use under `mode`.
    ///
    /// - Off: everything ([`Entitlements::UNLIMITED`]).
    /// - A shared organization: scales the tier's pool by `billing` (auto-snapping at or
    ///   above break-even while keeping all tier boolean capabilities intact), then applies
    ///   each override in place of the tier's value.
    /// - A space (`personal`): uses FREE's `max_storage_bytes`, `max_file_bytes`, and
    ///   `trash_retention_days`, disables `can_use_hosted_embeddings`, `can_require_sso`,
    ///   `can_use_org_webhooks`, and `can_manage_enterprise_policies`, and leaves member,
    ///   form, and mail caps unlimited; overrides do not reach it.
    #[must_use]
    pub fn resolve(
        mode: EntitlementMode,
        kind: OrgKind,
        tier: &Self,
        billing: BillingSelection,
        per_seat: Option<PerSeatScaling>,
        overrides: &EntitlementOverrides,
    ) -> Self {
        match (mode, kind) {
            (EntitlementMode::Off, _) => Self::UNLIMITED,
            (EntitlementMode::On, OrgKind::Personal) => Self {
                max_storage_bytes: tier.max_storage_bytes,
                max_file_bytes: tier.max_file_bytes,
                trash_retention_days: tier.trash_retention_days,
                can_use_hosted_embeddings: false,
                can_require_sso: false,
                can_use_org_webhooks: false,
                can_manage_enterprise_policies: false,
                ..Self::UNLIMITED
            },
            (EntitlementMode::On, OrgKind::Shared) => {
                let scaled = tier.for_billing(billing, per_seat);
                overrides.over(&scaled)
            }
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
