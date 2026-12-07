//! Orthogonal billing mode (`flat` vs `per_seat`), per-seat scaling rules, and the
//! Auto-Snap Pricing Invariant that converts dominated per-seat counts to flat-rate.

use serde::{Deserialize, Serialize};

use super::Tier;

/// How an organization's resource pools and seat cap are billed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BillingMode {
    /// Flat-rate pool with the tier's built-in member cap (or unlimited on paid tiers).
    #[default]
    Flat,
    /// Per-seat pool scaled linearly by `licensed_seats` up to the tier's break-even
    /// threshold, where it snaps automatically to [`BillingMode::Flat`].
    PerSeat,
}

/// A word that names no billing mode.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("no billing mode is called {0:?} (flat or per_seat)")]
pub struct ParseBillingModeError(String);

words!(
    BillingMode,
    ParseBillingModeError,
    Flat => "flat",
    PerSeat => "per_seat",
);

/// Per-seat pool scaling parameters from `entitlement_tiers` for tiers that support
/// [`BillingMode::PerSeat`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PerSeatScaling {
    /// Seat count at or above which `per_seat` automatically snaps to `flat`.
    pub break_even_seats: u32,
    /// Storage added per licensed seat in bytes (capped at the tier's flat pool).
    pub storage_bytes: u64,
    /// Monthly workspace mail added per licensed seat (capped at the tier's flat pool).
    pub mail_per_month: u64,
    /// Monthly form submissions added per licensed seat (capped at the tier's flat pool).
    pub forms_per_month: u64,
}

/// Why a requested `(tier, billing_mode, licensed_seats)` combination is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidBillingSelection {
    /// `per_seat` was requested on a flat-only tier (`free`, `edu`, or `enterprise`).
    #[error("per-seat billing is not available on the {0} tier")]
    UnsupportedTier(Tier),
    /// `per_seat` was requested without a `licensed_seats` count.
    #[error("licensedSeats is required when billingMode is per_seat")]
    SeatsRequired,
    /// `licensed_seats` was given without `billingMode: per_seat`.
    #[error("licensedSeats requires billingMode to be per_seat")]
    SeatsWithoutPerSeat,
    /// `licensed_seats` was zero or larger than what the store keeps (`i32::MAX`).
    #[error("licensedSeats must be a positive integer")]
    SeatsOutOfRange,
}

/// Normalized billing axis for an organization (`flat` or `per_seat` below break-even).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BillingSelection {
    /// Normalized billing mode.
    pub billing_mode: BillingMode,
    /// Licensed seat count (`Some(1..break_even)` when `per_seat`, `None` when `flat`).
    pub licensed_seats: Option<u32>,
    /// True when a `per_seat` selection at or above break-even snapped to `flat`.
    pub snapped_to_flat: bool,
}

impl BillingSelection {
    /// Flat-rate billing with no seat count.
    pub const FLAT: Self = Self {
        billing_mode: BillingMode::Flat,
        licensed_seats: None,
        snapped_to_flat: false,
    };

    /// Constructs a selection from already-stored row columns.
    #[must_use]
    pub const fn from_stored(billing_mode: BillingMode, licensed_seats: Option<u32>) -> Self {
        match billing_mode {
            BillingMode::Flat => Self::FLAT,
            BillingMode::PerSeat => Self {
                billing_mode: BillingMode::PerSeat,
                licensed_seats,
                snapped_to_flat: false,
            },
        }
    }

    /// Canonical Auto-Snap Pricing Invariant normalizer using the tier's default
    /// break-even threshold (`EDU_PRO >= 7`, `TEAM >= 5`, `TEAM_PRO >= 6`).
    ///
    /// # Errors
    ///
    /// Returns [`InvalidBillingSelection`] if `per_seat` is requested on a flat-only
    /// tier or with a missing/invalid seat count.
    pub fn normalize(
        tier: Tier,
        mode: BillingMode,
        seats: Option<u32>,
    ) -> Result<Self, InvalidBillingSelection> {
        Self::normalize_with_break_even(tier, mode, seats, tier.per_seat_break_even_seats())
    }

    /// Data-driven variant of [`Self::normalize`] taking the `per_seat_break_even_seats`
    /// read from `entitlement_tiers`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidBillingSelection`] if `per_seat` is requested on a tier with no
    /// per-seat break-even threshold or with a missing/out-of-range seat count.
    pub fn normalize_with_break_even(
        tier: Tier,
        mode: BillingMode,
        seats: Option<u32>,
        break_even_seats: Option<u32>,
    ) -> Result<Self, InvalidBillingSelection> {
        match mode {
            BillingMode::Flat => Ok(Self::FLAT),
            BillingMode::PerSeat => {
                let Some(break_even) = break_even_seats.filter(|_| tier.supports_per_seat()) else {
                    return Err(InvalidBillingSelection::UnsupportedTier(tier));
                };
                let Some(seats) = seats else {
                    return Err(InvalidBillingSelection::SeatsRequired);
                };
                if seats == 0 || i32::try_from(seats).is_err() {
                    return Err(InvalidBillingSelection::SeatsOutOfRange);
                }
                if seats >= break_even {
                    Ok(Self {
                        billing_mode: BillingMode::Flat,
                        licensed_seats: None,
                        snapped_to_flat: true,
                    })
                } else {
                    Ok(Self {
                        billing_mode: BillingMode::PerSeat,
                        licensed_seats: Some(seats),
                        snapped_to_flat: false,
                    })
                }
            }
        }
    }
}
