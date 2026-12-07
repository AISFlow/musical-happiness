//! Operator plan grant request validation, tier/billing resolution, and operator view.

use serde::{Deserialize, Serialize};

use super::wire::{EntitlementOverrides, EntitlementsView, TierEntitlements};
use super::{BillingMode, BillingSelection, Capability, InvalidBillingSelection, Tier};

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
    /// Orthogonal billing mode (`flat` or `per_seat`); left out, keeps current billing
    /// when the tier stays the same, or defaults to `flat` when changing tiers.
    pub billing_mode: Option<BillingMode>,
    /// Licensed seat count when `billingMode` is `per_seat` (auto-snaps to `flat` at or
    /// above the tier's break-even); must be omitted when `billingMode` is `flat`.
    pub licensed_seats: Option<u32>,
    /// Whether the organization is an alpha early adopter (allowed on `edu_pro`, `team`,
    /// or `team_pro`; defaults to `team` when `tier` is omitted on a non-eligible tier).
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
    /// Requested billing mode, if explicitly specified.
    pub billing_mode: Option<BillingMode>,
    /// Requested licensed seats, if explicitly specified.
    pub licensed_seats: Option<u32>,
    /// Whether the organization is marked as an alpha early adopter.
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
    /// An early adopter of the alpha on a tier other than `edu_pro`, `team`, or `team_pro`.
    #[error("an early adopter of the alpha must be on EDU_PRO, TEAM, or TEAM_PRO")]
    AlphaTier,
    /// Invalid billing mode or licensed seat count.
    #[error("{0}")]
    Billing(#[from] InvalidBillingSelection),
    /// An override the store cannot keep: zero where at least one is required, or past `i64::MAX`.
    #[error("the override of {0} is out of range")]
    Override(Capability),
}

impl EntitlementGrantRequest {
    /// The grant this asks for, checked: a reason, eligible alpha tier, valid billing
    /// fields, and overrides the store keeps.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidGrant`] for the first thing that makes it invalid.
    pub fn checked(self) -> Result<EntitlementGrant, InvalidGrant> {
        let reason = self.reason.trim();
        if reason.is_empty() || reason.chars().count() > GRANT_REASON_LONGEST {
            return Err(InvalidGrant::Reason);
        }
        if self.alpha_early_adopter
            && self
                .tier
                .is_some_and(|tier| !tier.allows_alpha_early_adopter())
        {
            return Err(InvalidGrant::AlphaTier);
        }
        check_billing_fields(self.tier, self.billing_mode, self.licensed_seats)?;
        check_overrides(&self.overrides)?;
        Ok(EntitlementGrant {
            tier: self.tier,
            billing_mode: self.billing_mode,
            licensed_seats: self.licensed_seats,
            alpha_early_adopter: self.alpha_early_adopter,
            overrides: self.overrides,
            reason: reason.to_owned(),
        })
    }
}

fn check_billing_fields(
    tier: Option<Tier>,
    billing_mode: Option<BillingMode>,
    licensed_seats: Option<u32>,
) -> Result<(), InvalidGrant> {
    match (billing_mode, licensed_seats) {
        (None | Some(BillingMode::Flat), Some(_)) => Err(InvalidGrant::Billing(
            InvalidBillingSelection::SeatsWithoutPerSeat,
        )),
        (Some(BillingMode::PerSeat), seats) => {
            if let Some(tier) = tier {
                BillingSelection::normalize(tier, BillingMode::PerSeat, seats)?;
                return Ok(());
            }
            match seats {
                None => Err(InvalidGrant::Billing(
                    InvalidBillingSelection::SeatsRequired,
                )),
                Some(0) => Err(InvalidGrant::Billing(
                    InvalidBillingSelection::SeatsOutOfRange,
                )),
                Some(n) if i32::try_from(n).is_err() => Err(InvalidGrant::Billing(
                    InvalidBillingSelection::SeatsOutOfRange,
                )),
                Some(_) => Ok(()),
            }
        }
        (Some(BillingMode::Flat) | None, None) => Ok(()),
    }
}

fn check_overrides(overrides: &EntitlementOverrides) -> Result<(), InvalidGrant> {
    if overrides.max_members == Some(0) {
        return Err(InvalidGrant::Override(Capability::MaxMembers));
    }
    if overrides
        .trash_retention_days
        .is_some_and(|days| days == 0 || i32::try_from(days).is_err())
    {
        return Err(InvalidGrant::Override(Capability::TrashRetentionDays));
    }
    for capability in Capability::ALL {
        if overrides
            .number(capability)
            .is_some_and(|count| i64::try_from(count).is_err())
        {
            return Err(InvalidGrant::Override(capability));
        }
    }
    Ok(())
}

impl EntitlementGrant {
    /// The tier an organization on `current` is on with this grant: for an alpha early
    /// adopter, the requested tier if given, else `current` when eligible, else `TEAM`;
    /// otherwise the requested tier or `current`.
    #[must_use]
    pub fn tier_over(&self, current: Tier) -> Tier {
        if self.alpha_early_adopter {
            match self.tier {
                Some(tier) => tier,
                None if current.allows_alpha_early_adopter() => current,
                None => Tier::Team,
            }
        } else {
            self.tier.unwrap_or(current)
        }
    }

    /// Resolves and auto-snaps the billing selection over `current_tier` and
    /// `current_billing`, using `break_even_seats` from `entitlement_tiers` for the
    /// resulting `next_tier`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidBillingSelection`] if `per_seat` is explicitly requested on a
    /// tier that does not support per-seat billing.
    pub fn billing_over(
        &self,
        current_tier: Tier,
        current_billing: BillingSelection,
        next_tier: Tier,
        break_even_seats: Option<u32>,
    ) -> Result<BillingSelection, InvalidBillingSelection> {
        if let Some(mode) = self.billing_mode {
            return BillingSelection::normalize_with_break_even(
                next_tier,
                mode,
                self.licensed_seats,
                break_even_seats,
            );
        }
        let tier_changed = next_tier != current_tier;
        if !tier_changed
            && current_billing.billing_mode == BillingMode::PerSeat
            && next_tier.supports_per_seat()
        {
            return BillingSelection::normalize_with_break_even(
                next_tier,
                BillingMode::PerSeat,
                current_billing.licensed_seats,
                break_even_seats,
            );
        }
        Ok(BillingSelection::FLAT)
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
    /// Orthogonal billing mode (`flat` | `per_seat`).
    pub billing_mode: BillingMode,
    /// Licensed seat count when `billing_mode` is `per_seat`; `null` when `flat`.
    pub licensed_seats: Option<u32>,
    /// Whether it is an early adopter of the alpha.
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
    /// Full tier catalog (from `entitlement_tiers`, within server ceilings) so `/admin`
    /// hard-codes no tier limits or break-even thresholds.
    pub tiers: Vec<TierEntitlements>,
}
