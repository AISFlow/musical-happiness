//! Server-owned plan quote resolution, metered usage thresholds (with `form_grace`),
//! and EDU self-service status computation.
//!
//! Kept inside `entitlements` so tier-specific rules (`Tier::Edu`,
//! `Tier::supports_per_seat`, `Tier::per_seat_break_even_seats`, `form_grace`) live in
//! one place and are never recomputed by clients.

use serde::{Deserialize, Serialize};

use super::wire::{EntitlementsView, UsageMeters};
use super::{
    BillingMode, BillingSelection, Capability, Ceilings, Entitlements, InvalidBillingSelection,
    Limit, PerSeatScaling, Tier, form_grace,
};

/// Percentage threshold (`used / limit`) at or above which a meter enters [`MeterState::Near`].
const NEAR_PERCENT_NUMERATOR: u128 = 80;
const NEAR_PERCENT_DENOMINATOR: u128 = 100;

/// Request body for quoting a plan's normalized billing mode and resolved pools
/// (`POST /api/v1/org/{orgId}/plan-quote` and `POST /api/v1/operator/plan-quote`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanQuoteRequest {
    /// Capability tier to quote.
    pub tier: Tier,
    /// Requested orthogonal billing mode (`flat` or `per_seat`).
    pub billing_mode: BillingMode,
    /// Requested licensed seat count when `billingMode` is `per_seat`; omitted or `null`
    /// when `billingMode` is `flat`.
    #[serde(default)]
    pub seats: Option<u32>,
}

/// Server-computed billing normalization and resolved entitlements for a requested plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanQuote {
    /// Effective billing mode after applying the Auto-Snap Pricing Invariant (`flat` or
    /// `per_seat`).
    pub billing_mode: BillingMode,
    /// Effective licensed seat count (`null` when `billingMode` is `flat`).
    pub licensed_seats: Option<u32>,
    /// True when a `per_seat` request at or above the tier's break-even threshold snapped
    /// automatically to `flat`.
    pub snapped_to_flat: bool,
    /// Break-even seat count of the quoted tier, if it supports `per_seat` billing.
    pub break_even_seats: Option<u32>,
    /// Resolved capabilities for the quoted tier and billing mode within server ceilings.
    pub entitlements: EntitlementsView,
}

impl PlanQuote {
    /// Resolves a quote from a tier's flat entitlements, optional per-seat scaling rules,
    /// and server ceilings using [`BillingSelection::normalize_with_break_even`] and
    /// [`Entitlements::for_billing`].
    ///
    /// # Errors
    ///
    /// Returns [`InvalidBillingSelection`] when `per_seat` is requested on a flat-only
    /// tier, or when `seats` is missing, out of range, or supplied for `flat` billing.
    pub fn resolve(
        request: PlanQuoteRequest,
        flat_entitlements: Entitlements,
        per_seat: Option<PerSeatScaling>,
        ceilings: Ceilings,
    ) -> Result<Self, InvalidBillingSelection> {
        let break_even = per_seat
            .filter(|_| request.tier.supports_per_seat())
            .map(|scaling| scaling.break_even_seats);
        let billing = BillingSelection::normalize_with_break_even(
            request.tier,
            request.billing_mode,
            request.seats,
            break_even,
        )?;
        let snapped_to_flat = request.billing_mode == BillingMode::PerSeat
            && billing.billing_mode == BillingMode::Flat;
        let entitlements = flat_entitlements
            .for_billing(billing, per_seat)
            .within(ceilings);
        Ok(Self {
            billing_mode: billing.billing_mode,
            licensed_seats: billing.licensed_seats,
            snapped_to_flat,
            break_even_seats: break_even,
            entitlements: entitlements.into(),
        })
    }
}

/// Threshold standing of one metered capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeterState {
    /// Comfortably below the limit, or unlimited.
    Ok,
    /// At or above 80% of the nominal cap, or within `form_grace` where the server still
    /// accepts submissions.
    Near,
    /// At the effective refusal cap (including `form_grace` for forms); the next write is
    /// refused.
    Over,
    /// Strictly past the effective refusal cap (e.g. after a downgrade), or hard-capped
    /// at zero.
    Blocked,
}

/// One metered capability of an organization, with server-computed percentage and state
/// (accounting for [`form_grace`] on [`Capability::FormSubmissionsPerMonth`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageMeter {
    /// Metered capability (`max_members`, `max_storage_bytes`,
    /// `form_submissions_per_month`, or `workspace_mail_per_month`).
    pub capability: Capability,
    /// Current usage count (bytes for `max_storage_bytes`).
    pub used: u64,
    /// Nominal cap within server ceilings; `null` when unlimited.
    pub limit: Option<u64>,
    /// Percentage of `limit` used (`0..=100`); `null` when `limit` is `null`.
    pub percent: Option<u8>,
    /// Server-computed threshold state (`ok`, `near`, `over`, or `blocked`).
    pub state: MeterState,
}

impl UsageMeter {
    /// Builds all four organization usage meters in display order, applying [`form_grace`]
    /// to [`Capability::FormSubmissionsPerMonth`] so usage inside grace reports
    /// [`MeterState::Near`] rather than [`MeterState::Over`].
    #[must_use]
    pub fn for_usage(entitlements: &Entitlements, usage: &UsageMeters) -> Vec<Self> {
        vec![
            Self::compute(
                Capability::MaxMembers,
                usage.members,
                entitlements.max_members,
                0,
            ),
            Self::compute(
                Capability::MaxStorageBytes,
                usage.storage_bytes,
                entitlements.max_storage_bytes,
                0,
            ),
            Self::compute(
                Capability::FormSubmissionsPerMonth,
                usage.form_submissions,
                entitlements.form_submissions_per_month,
                entitlements
                    .form_submissions_per_month
                    .get()
                    .map_or(0, form_grace),
            ),
            Self::compute(
                Capability::WorkspaceMailPerMonth,
                usage.workspace_mail,
                entitlements.workspace_mail_per_month,
                0,
            ),
        ]
    }

    /// Computes one meter from its current `used` value, nominal `limit`, and additional
    /// `grace` accepted before refusal.
    #[must_use]
    pub fn compute(capability: Capability, used: u64, limit: Limit, grace: u64) -> Self {
        let Some(cap) = limit.get() else {
            return Self {
                capability,
                used,
                limit: None,
                percent: None,
                state: MeterState::Ok,
            };
        };
        if cap == 0 {
            return Self {
                capability,
                used,
                limit: Some(0),
                percent: Some(if used > 0 { 100 } else { 0 }),
                state: MeterState::Blocked,
            };
        }
        let floored = (u128::from(used) * 100) / u128::from(cap);
        let percent = u8::try_from(floored.min(100)).unwrap_or(100);
        let hard_cap = cap.saturating_add(grace);
        let state = if used > hard_cap {
            MeterState::Blocked
        } else if used == hard_cap {
            MeterState::Over
        } else if u128::from(used) * NEAR_PERCENT_DENOMINATOR
            >= u128::from(cap) * NEAR_PERCENT_NUMERATOR
        {
            MeterState::Near
        } else {
            MeterState::Ok
        };
        Self {
            capability,
            used,
            limit: Some(cap),
            percent: Some(percent),
            state,
        }
    }
}

/// Where an organization stands in EDU self-service verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EduStatus {
    /// Not eligible for EDU self-service verification and not self-verified on EDU
    /// (including non-FREE tiers and operator-granted EDU organizations without a
    /// self-service verification record).
    None,
    /// Eligible on FREE to start EDU self-service verification.
    Requestable,
    /// Eligible on FREE with an unexpired EDU verification request waiting for confirmation.
    Pending,
    /// Currently on the EDU tier with a completed verification record.
    Verified,
}

/// Whether an organization can start EDU self-service verification and whether an
/// unexpired request is already pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EduRequestState {
    /// Not eligible to start EDU self-service verification (wrong tier, non-grantable, or
    /// server mail/signing disabled).
    Ineligible,
    /// Eligible to start EDU self-service verification with no pending request.
    Requestable,
    /// Eligible to start EDU self-service verification with an unexpired pending request.
    Pending,
}

impl EduStatus {
    /// Resolves the organization's EDU verification status on the server.
    #[must_use]
    pub const fn resolve(
        tier: Tier,
        request: EduRequestState,
        edu_verified_at: Option<i64>,
    ) -> Self {
        if matches!(tier, Tier::Edu) && edu_verified_at.is_some() {
            return Self::Verified;
        }
        match request {
            EduRequestState::Ineligible => Self::None,
            EduRequestState::Requestable => Self::Requestable,
            EduRequestState::Pending => Self::Pending,
        }
    }
}
