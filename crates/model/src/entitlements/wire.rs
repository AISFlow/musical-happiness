//! The entitlements as the API tells them: resolved views, overrides, tier rows, and
//! organization usage responses.

use serde::{Deserialize, Serialize};

use super::{
    BillingMode, Capability, EduStatus, Entitlements, Limit, PerSeatScaling, Tier, UsageMeter,
};

/// What an operator sets in place of the values of an organization's tier, each on its
/// own: a value takes its tier's value's place, raising it as well as lowering it; none
/// (`null` or left out) keeps the tier's. An override is a number, never no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct EntitlementOverrides {
    /// Members of the organization.
    pub max_members: Option<u64>,
    /// Bytes of files stored across the organization.
    pub max_storage_bytes: Option<u64>,
    /// Bytes of one file.
    pub max_file_bytes: Option<u64>,
    /// Cards its forms take in a calendar month (UTC).
    pub form_submissions_per_month: Option<u64>,
    /// Messages of its workspaces' mail in a calendar month (UTC).
    pub workspace_mail_per_month: Option<u64>,
    /// Whether it may take only sessions made through its provider.
    pub can_require_sso: Option<bool>,
    /// Personal API tokens one member has that reach its workspaces.
    pub max_api_tokens_per_member: Option<u64>,
    /// Webhooks of the organization.
    pub max_org_webhooks: Option<u64>,
    /// Whether it may hide the "Powered by fvoci" badge on public intake forms.
    pub can_hide_form_badge: Option<bool>,
    /// Whether its administrators may export the organization audit log.
    pub can_export_audit_log: Option<bool>,
    /// Days deleted items stay in the trash (`>= 1`).
    pub trash_retention_days: Option<u32>,
    /// Whether it may index embeddings with its own key (BYOK).
    pub can_use_byok_embeddings: Option<bool>,
    /// Whether it may use platform-hosted embeddings.
    pub can_use_hosted_embeddings: Option<bool>,
    /// Whether it may enforce private / on-prem embedding policies.
    pub can_enforce_private_embeddings: Option<bool>,
    /// Whether it may index HWP/HWPX documents for RAG.
    pub can_use_hwp_rag: Option<bool>,
    /// Whether it may edit documents in HWP Studio.
    pub can_edit_hwp_studio: Option<bool>,
    /// Whether it may ingest papers via DOI / arXiv.
    pub can_ingest_doi_arxiv: Option<bool>,
    /// Whether it may use FSRS spaced-repetition scheduling.
    pub can_use_fsrs: Option<bool>,
    /// Whether it may seal immutable document revisions.
    pub can_seal_revisions: Option<bool>,
    /// Whether it may create and enable board automations.
    pub can_use_board_automations: Option<bool>,
    /// Whether it may create and test organization webhooks.
    pub can_use_org_webhooks: Option<bool>,
    /// Whether it may manage multi-IdP SSO and enterprise security policies.
    pub can_manage_enterprise_policies: Option<bool>,
}

impl EntitlementOverrides {
    /// The values of `tier` with these in their place.
    #[must_use]
    pub fn over(&self, tier: &Entitlements) -> Entitlements {
        let number = |set: Option<u64>, of_tier: Limit| set.map_or(of_tier, Limit::AtMost);
        Entitlements {
            max_members: number(self.max_members, tier.max_members),
            max_storage_bytes: number(self.max_storage_bytes, tier.max_storage_bytes),
            max_file_bytes: number(self.max_file_bytes, tier.max_file_bytes),
            form_submissions_per_month: number(
                self.form_submissions_per_month,
                tier.form_submissions_per_month,
            ),
            workspace_mail_per_month: number(
                self.workspace_mail_per_month,
                tier.workspace_mail_per_month,
            ),
            can_require_sso: self.can_require_sso.unwrap_or(tier.can_require_sso),
            max_api_tokens_per_member: number(
                self.max_api_tokens_per_member,
                tier.max_api_tokens_per_member,
            ),
            max_org_webhooks: number(self.max_org_webhooks, tier.max_org_webhooks),
            can_hide_form_badge: self.can_hide_form_badge.unwrap_or(tier.can_hide_form_badge),
            can_export_audit_log: self
                .can_export_audit_log
                .unwrap_or(tier.can_export_audit_log),
            trash_retention_days: self.trash_retention_days.or(tier.trash_retention_days),
            can_use_byok_embeddings: self
                .can_use_byok_embeddings
                .unwrap_or(tier.can_use_byok_embeddings),
            can_use_hosted_embeddings: self
                .can_use_hosted_embeddings
                .unwrap_or(tier.can_use_hosted_embeddings),
            can_enforce_private_embeddings: self
                .can_enforce_private_embeddings
                .unwrap_or(tier.can_enforce_private_embeddings),
            can_use_hwp_rag: self.can_use_hwp_rag.unwrap_or(tier.can_use_hwp_rag),
            can_edit_hwp_studio: self.can_edit_hwp_studio.unwrap_or(tier.can_edit_hwp_studio),
            can_ingest_doi_arxiv: self
                .can_ingest_doi_arxiv
                .unwrap_or(tier.can_ingest_doi_arxiv),
            can_use_fsrs: self.can_use_fsrs.unwrap_or(tier.can_use_fsrs),
            can_seal_revisions: self.can_seal_revisions.unwrap_or(tier.can_seal_revisions),
            can_use_board_automations: self
                .can_use_board_automations
                .unwrap_or(tier.can_use_board_automations),
            can_use_org_webhooks: self
                .can_use_org_webhooks
                .unwrap_or(tier.can_use_org_webhooks),
            can_manage_enterprise_policies: self
                .can_manage_enterprise_policies
                .unwrap_or(tier.can_manage_enterprise_policies),
        }
    }

    /// The override of a capability that is a number, if one is set.
    #[must_use]
    pub fn number(&self, capability: Capability) -> Option<u64> {
        match capability {
            Capability::MaxMembers => self.max_members,
            Capability::MaxStorageBytes => self.max_storage_bytes,
            Capability::MaxFileBytes => self.max_file_bytes,
            Capability::FormSubmissionsPerMonth => self.form_submissions_per_month,
            Capability::WorkspaceMailPerMonth => self.workspace_mail_per_month,
            Capability::MaxApiTokensPerMember => self.max_api_tokens_per_member,
            Capability::MaxOrgWebhooks => self.max_org_webhooks,
            Capability::TrashRetentionDays => self.trash_retention_days.map(u64::from),
            Capability::CanRequireSso
            | Capability::CanHideFormBadge
            | Capability::CanExportAuditLog
            | Capability::CanUseByokEmbeddings
            | Capability::CanUseHostedEmbeddings
            | Capability::CanEnforcePrivateEmbeddings
            | Capability::CanUseHwpRag
            | Capability::CanEditHwpStudio
            | Capability::CanIngestDoiArxiv
            | Capability::CanUseFsrs
            | Capability::CanSealRevisions
            | Capability::CanUseBoardAutomations
            | Capability::CanUseOrgWebhooks
            | Capability::CanManageEnterprisePolicies => None,
        }
    }
}

/// Resolved entitlements as the API writes them: a number, or `null` for no limit.
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat capability flags matching the OpenAPI wire contract"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntitlementsView {
    /// Members of the organization.
    pub max_members: Option<u64>,
    /// Bytes of files stored across the organization, within the server's limit.
    pub max_storage_bytes: Option<u64>,
    /// Bytes of one file, within the server's limit.
    pub max_file_bytes: Option<u64>,
    /// Cards its forms take in a calendar month (UTC), before the tenth more that is
    /// taken so that nobody who answers loses what they wrote.
    pub form_submissions_per_month: Option<u64>,
    /// Messages of its workspaces' mail in a calendar month (UTC).
    pub workspace_mail_per_month: Option<u64>,
    /// Whether it may take only sessions made through its provider.
    pub can_require_sso: bool,
    /// Personal API tokens one member has that reach its workspaces.
    pub max_api_tokens_per_member: Option<u64>,
    /// Webhooks of the organization.
    pub max_org_webhooks: Option<u64>,
    /// Whether it may hide the "Powered by fvoci" badge on public intake forms.
    pub can_hide_form_badge: bool,
    /// Whether its administrators may export the organization audit log.
    pub can_export_audit_log: bool,
    /// Days deleted items stay in the trash (`null` = indefinite).
    pub trash_retention_days: Option<u32>,
    /// Whether it may index embeddings with its own key (BYOK).
    pub can_use_byok_embeddings: bool,
    /// Whether it may use platform-hosted embeddings.
    pub can_use_hosted_embeddings: bool,
    /// Whether it may enforce private / on-prem embedding policies.
    pub can_enforce_private_embeddings: bool,
    /// Whether it may index HWP/HWPX documents for RAG.
    pub can_use_hwp_rag: bool,
    /// Whether it may edit documents in HWP Studio.
    pub can_edit_hwp_studio: bool,
    /// Whether it may ingest papers via DOI / arXiv.
    pub can_ingest_doi_arxiv: bool,
    /// Whether it may use FSRS spaced-repetition scheduling.
    pub can_use_fsrs: bool,
    /// Whether it may seal immutable document revisions.
    pub can_seal_revisions: bool,
    /// Whether it may create and enable board automations.
    pub can_use_board_automations: bool,
    /// Whether it may create and test organization webhooks.
    pub can_use_org_webhooks: bool,
    /// Whether it may manage multi-IdP SSO and enterprise security policies.
    pub can_manage_enterprise_policies: bool,
}

impl From<Entitlements> for EntitlementsView {
    fn from(resolved: Entitlements) -> Self {
        Self {
            max_members: resolved.max_members.get(),
            max_storage_bytes: resolved.max_storage_bytes.get(),
            max_file_bytes: resolved.max_file_bytes.get(),
            form_submissions_per_month: resolved.form_submissions_per_month.get(),
            workspace_mail_per_month: resolved.workspace_mail_per_month.get(),
            can_require_sso: resolved.can_require_sso,
            max_api_tokens_per_member: resolved.max_api_tokens_per_member.get(),
            max_org_webhooks: resolved.max_org_webhooks.get(),
            can_hide_form_badge: resolved.can_hide_form_badge,
            can_export_audit_log: resolved.can_export_audit_log,
            trash_retention_days: resolved.trash_retention_days,
            can_use_byok_embeddings: resolved.can_use_byok_embeddings,
            can_use_hosted_embeddings: resolved.can_use_hosted_embeddings,
            can_enforce_private_embeddings: resolved.can_enforce_private_embeddings,
            can_use_hwp_rag: resolved.can_use_hwp_rag,
            can_edit_hwp_studio: resolved.can_edit_hwp_studio,
            can_ingest_doi_arxiv: resolved.can_ingest_doi_arxiv,
            can_use_fsrs: resolved.can_use_fsrs,
            can_seal_revisions: resolved.can_seal_revisions,
            can_use_board_automations: resolved.can_use_board_automations,
            can_use_org_webhooks: resolved.can_use_org_webhooks,
            can_manage_enterprise_policies: resolved.can_manage_enterprise_policies,
        }
    }
}

/// One tier row from `entitlement_tiers`, within the server's ceilings, including
/// data-driven per-seat scaling thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierEntitlements {
    /// The tier.
    pub tier: Tier,
    /// What this tier grants in flat mode, within the server's ceilings.
    pub entitlements: EntitlementsView,
    /// Seat count at or above which `per_seat` snaps automatically to `flat`; `null` for
    /// flat-only tiers (`free`, `edu`, `enterprise`).
    pub per_seat_break_even_seats: Option<u32>,
    /// Storage added per licensed seat in bytes (`null` for flat-only tiers).
    pub per_seat_storage_bytes: Option<u64>,
    /// Monthly workspace mail added per licensed seat (`null` for flat-only tiers).
    pub per_seat_mail_per_month: Option<u64>,
    /// Monthly form submissions added per licensed seat (`null` for flat-only tiers).
    pub per_seat_forms_per_month: Option<u64>,
    /// Whether this tier supports orthogonal `per_seat` billing.
    pub supports_per_seat: bool,
    /// Whether an operator may mark an organization on this tier as an alpha early adopter.
    pub allows_alpha_early_adopter: bool,
}

impl TierEntitlements {
    /// Builds a [`TierEntitlements`] view from a tier, resolved flat entitlements, and
    /// optional per-seat scaling rules.
    #[must_use]
    pub fn from_parts(
        tier: Tier,
        entitlements: Entitlements,
        per_seat: Option<PerSeatScaling>,
    ) -> Self {
        Self {
            tier,
            entitlements: entitlements.into(),
            per_seat_break_even_seats: per_seat.map(|s| s.break_even_seats),
            per_seat_storage_bytes: per_seat.map(|s| s.storage_bytes),
            per_seat_mail_per_month: per_seat.map(|s| s.mail_per_month),
            per_seat_forms_per_month: per_seat.map(|s| s.forms_per_month),
            supports_per_seat: tier.supports_per_seat() && per_seat.is_some(),
            allows_alpha_early_adopter: tier.allows_alpha_early_adopter(),
        }
    }
}

/// What an organization used of its entitlements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageMeters {
    /// Its members.
    pub members: u64,
    /// The bytes of its files.
    pub storage_bytes: u64,
    /// The cards its forms took this month.
    pub form_submissions: u64,
    /// The messages of its workspaces' mail this month.
    pub workspace_mail: u64,
}

/// An organization's entitlements and what it used of them
/// (`GET /api/v1/org/{orgId}/usage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgUsage {
    /// Whether this server bounds organizations by their plans; when not, every
    /// entitlement is without limit but the server's own.
    pub enforced: bool,
    /// The organization's tier.
    pub tier: Tier,
    /// Orthogonal billing mode (`flat` | `per_seat`).
    pub billing_mode: BillingMode,
    /// Licensed seat count when `billing_mode` is `per_seat`; `null` when `flat`.
    pub licensed_seats: Option<u32>,
    /// What it may use, resolved.
    pub entitlements: EntitlementsView,
    /// What it used.
    pub usage: UsageMeters,
    /// Server-computed threshold meters for metered capabilities (accounting for
    /// `form_grace` on `form_submissions_per_month`).
    pub meters: Vec<UsageMeter>,
    /// The month (UTC) the monthly meters count, `YYYY-MM`.
    pub period: String,
    /// When the monthly meters start anew, in milliseconds since the Unix epoch.
    pub resets_at: i64,
    /// What every tier grants (from `entitlement_tiers`, within server ceilings).
    pub tiers: Vec<TierEntitlements>,
    /// Whether this organization is eligible to start EDU self-service verification.
    pub can_request_edu: bool,
    /// Server-computed EDU self-service verification standing (`none`, `requestable`,
    /// `pending`, or `verified`).
    pub edu_status: EduStatus,
    /// When this organization completed EDU verification, in milliseconds since the Unix
    /// epoch; `null` if it has not.
    pub edu_verified_at: Option<i64>,
}
