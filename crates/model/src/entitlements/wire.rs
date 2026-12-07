//! The entitlements as the API tells them: to an organization's administrators with
//! its usage, and to the operator who sets its plan.

use serde::{Deserialize, Serialize};

use super::{Capability, Entitlements, Limit, Tier};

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
    /// Whether its members may edit and save Hangul (`.hwp`, `.hwpx`) documents in the web studio.
    pub can_edit_hwp_studio: Option<bool>,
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
            can_edit_hwp_studio: self.can_edit_hwp_studio.unwrap_or(tier.can_edit_hwp_studio),
        }
    }
}

/// Resolved entitlements as the API writes them: a number, or `null` for no limit.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each capability flag is an independent boolean entitlement in the wire contract"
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
    /// Whether its members may edit and save Hangul (`.hwp`, `.hwpx`) documents in the web studio.
    pub can_edit_hwp_studio: bool,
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
            can_edit_hwp_studio: resolved.can_edit_hwp_studio,
        }
    }
}

/// One tier row from `entitlement_tiers`, within the server's ceilings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TierEntitlements {
    /// The tier.
    pub tier: Tier,
    /// What this tier grants, within the server's ceilings.
    pub entitlements: EntitlementsView,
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
    /// What it may use, resolved.
    pub entitlements: EntitlementsView,
    /// What it used.
    pub usage: UsageMeters,
    /// The month (UTC) the monthly meters count, `YYYY-MM`.
    pub period: String,
    /// When the monthly meters start anew, in milliseconds since the Unix epoch.
    pub resets_at: i64,
    /// What every tier grants (from `entitlement_tiers`, within server ceilings).
    pub tiers: Vec<TierEntitlements>,
    /// Whether this organization is eligible to start EDU self-service verification.
    pub can_request_edu: bool,
    /// When this organization completed EDU verification, in milliseconds since the Unix
    /// epoch; `null` if it has not.
    pub edu_verified_at: Option<i64>,
}

/// OpenAPI schema for [`EntitlementGrantRequest::overrides`]: identical to
/// [`EntitlementOverrides`], registered separately so request callers may omit any
/// capability while response `EntitlementOverrides` keeps every field required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct EntitlementGrantOverrides;

impl utoipa::PartialSchema for EntitlementGrantOverrides {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        <EntitlementOverrides as utoipa::PartialSchema>::schema()
    }
}

impl utoipa::ToSchema for EntitlementGrantOverrides {
    fn name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("EntitlementGrantOverrides")
    }
}

/// What an operator sets of an organization's plan
/// (`PUT /api/v1/operator/orgs/{orgId}/entitlements`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct EntitlementGrantRequest {
    /// The tier; left out, the tier it has.
    pub tier: Option<Tier>,
    /// Whether the organization is on TEAM as an early adopter of the alpha: TEAM is
    /// set with it, and no other tier may be.
    pub alpha_early_adopter: bool,
    /// The overrides, all of them: one left out is taken away.
    #[schema(value_type = EntitlementGrantOverrides)]
    pub overrides: EntitlementOverrides,
    /// Why, recorded in `operator_audit_log` (1-500 chars).
    pub reason: String,
}

/// The longest reason of a grant, in characters.
pub const GRANT_REASON_LONGEST: usize = 500;

/// What an operator sets of an organization's plan, checked
/// ([`EntitlementGrantRequest::checked`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitlementGrant {
    /// The tier; `None` keeps the one the organization is on.
    pub tier: Option<Tier>,
    /// Whether the organization is on TEAM as an early adopter of the alpha.
    pub alpha_early_adopter: bool,
    /// The overrides, each within what the store keeps.
    pub overrides: EntitlementOverrides,
    /// Why, trimmed: 1 to [`GRANT_REASON_LONGEST`] characters.
    pub reason: String,
}

/// What makes a grant one an operator may not make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidGrant {
    /// No reason, or a longer one than [`GRANT_REASON_LONGEST`] characters.
    #[error("a reason of 1 to 500 characters is required")]
    Reason,
    /// An early adopter of the alpha on another tier than TEAM.
    #[error("an early adopter of the alpha is on TEAM")]
    AlphaIsTeam,
    /// An override the store cannot keep: no members at all, or past `i64::MAX`.
    #[error("the override of {0} is out of range")]
    Override(Capability),
}

impl EntitlementGrantRequest {
    /// The grant this asks for, checked: a reason, TEAM with the alpha's toggle, and
    /// overrides the store keeps (at least one member).
    ///
    /// # Errors
    ///
    /// Returns [`InvalidGrant`] for the first thing that makes it none.
    pub fn checked(self) -> Result<EntitlementGrant, InvalidGrant> {
        let reason = self.reason.trim();
        if reason.is_empty() || reason.chars().count() > GRANT_REASON_LONGEST {
            return Err(InvalidGrant::Reason);
        }
        if self.alpha_early_adopter && self.tier.is_some_and(|tier| tier != Tier::Team) {
            return Err(InvalidGrant::AlphaIsTeam);
        }
        let overrides = self.overrides;
        if overrides.max_members == Some(0) {
            return Err(InvalidGrant::Override(Capability::MaxMembers));
        }
        for capability in Capability::ALL {
            if overrides
                .number(capability)
                .is_some_and(|count| i64::try_from(count).is_err())
            {
                return Err(InvalidGrant::Override(capability));
            }
        }
        Ok(EntitlementGrant {
            tier: self.tier,
            alpha_early_adopter: self.alpha_early_adopter,
            overrides,
            reason: reason.to_owned(),
        })
    }
}

impl EntitlementGrant {
    /// The tier an organization on `current` is on with this grant: TEAM for an early
    /// adopter of the alpha, else the one asked for, else `current`.
    #[must_use]
    pub fn tier_over(&self, current: Tier) -> Tier {
        if self.alpha_early_adopter {
            Tier::Team
        } else {
            self.tier.unwrap_or(current)
        }
    }
}

impl EntitlementOverrides {
    /// The override of a capability that is a number, if one is set.
    #[must_use]
    pub const fn number(&self, capability: Capability) -> Option<u64> {
        match capability {
            Capability::MaxMembers => self.max_members,
            Capability::MaxStorageBytes => self.max_storage_bytes,
            Capability::MaxFileBytes => self.max_file_bytes,
            Capability::FormSubmissionsPerMonth => self.form_submissions_per_month,
            Capability::WorkspaceMailPerMonth => self.workspace_mail_per_month,
            Capability::MaxApiTokensPerMember => self.max_api_tokens_per_member,
            Capability::MaxOrgWebhooks => self.max_org_webhooks,
            Capability::CanRequireSso
            | Capability::CanHideFormBadge
            | Capability::CanExportAuditLog
            | Capability::CanEditHwpStudio => None,
        }
    }
}

/// An organization's plan as its operator sees and sets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorOrgEntitlements {
    /// The organization.
    pub org_id: String,
    /// Its name.
    pub name: String,
    /// Its tier.
    pub tier: Tier,
    /// Whether it is on TEAM as an early adopter of the alpha.
    pub alpha_early_adopter: bool,
    /// The overrides set.
    pub overrides: EntitlementOverrides,
    /// Who set the plan last, if an operator did.
    pub granted_by: Option<String>,
    /// When the plan was set last.
    pub granted_at: i64,
    /// Why it was set last; empty for the plan an organization starts on.
    pub reason: String,
    /// What the organization may use with this plan, were the plans enforced, within
    /// the server's limits.
    pub entitlements: EntitlementsView,
}
