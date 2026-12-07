/**
 * Pure, API-driven billing mode normalization (Auto-Snap Pricing Invariant) and per-seat
 * pool preview helpers. Hard-codes zero tier limits or break-even numbers: every threshold
 * and per-seat step is read from the server's tier catalog rows.
 */

/** Orthogonal billing mode supported by the server's entitlement model. */
export type PlanBillingMode = 'flat' | 'per_seat';

/** Minimum pool shape scaled by per-seat billing. */
export interface ScalablePool {
  maxMembers: number | null;
  maxStorageBytes: number | null;
  formSubmissionsPerMonth: number | null;
  workspaceMailPerMonth: number | null;
}

/** Structural shape of a tier catalog row returned by the server API. */
export interface BillingTierRow<E extends ScalablePool = ScalablePool> {
  entitlements: E;
  perSeatBreakEvenSeats: number | null;
  perSeatStorageBytes: number | null;
  perSeatMailPerMonth: number | null;
  perSeatFormsPerMonth: number | null;
}

/** Result of normalizing `(tierRow, mode, seats)` under the Auto-Snap Pricing Invariant. */
export interface NormalizedBilling {
  billingMode: PlanBillingMode;
  licensedSeats: number | null;
  /** True when a `per_seat` count at or above `perSeatBreakEvenSeats` snapped to `flat`. */
  snappedToFlat: boolean;
  /** Break-even seat count of the tier, if it supports per-seat billing. */
  breakEvenSeats: number | null;
}

/** Combined normalized billing state and resolved pool preview for a tier row. */
export interface ResolvedTierPool<E extends ScalablePool = ScalablePool> {
  billing: NormalizedBilling;
  entitlements: E;
}

/** Whether `row` supports orthogonal `per_seat` billing (driven by API metadata). */
export function supportsPerSeat(row: BillingTierRow | undefined): boolean {
  return (
    row !== undefined &&
    row.perSeatBreakEvenSeats !== null &&
    row.perSeatBreakEvenSeats >= 2 &&
    row.perSeatStorageBytes !== null &&
    row.perSeatMailPerMonth !== null &&
    row.perSeatFormsPerMonth !== null
  );
}

/**
 * Whether `row` is eligible for the alpha early adopter flag (the paid self-serve tiers
 * that carry per-seat scaling metadata).
 */
export function allowsAlphaEarlyAdopter(row: BillingTierRow | undefined): boolean {
  return supportsPerSeat(row);
}

/**
 * Auto-Snap Pricing Invariant:
 * - On flat-only tiers (`perSeatBreakEvenSeats === null`), always returns `flat` (`null` seats).
 * - On per-seat tiers, any seat count `>= perSeatBreakEvenSeats` (`EDU_PRO >= 7`, `TEAM >= 5`,
 *   `TEAM_PRO >= 6` from the server catalog) automatically snaps `billingMode` to `'flat'`
 *   with `licensedSeats: null` and `snappedToFlat: true` so users/operators never overpay.
 */
export function normalizeBilling(
  row: BillingTierRow | undefined,
  mode: PlanBillingMode,
  seats: number | null,
): NormalizedBilling {
  const breakEven = row?.perSeatBreakEvenSeats ?? null;
  if (!supportsPerSeat(row) || breakEven === null || mode === 'flat') {
    return {
      billingMode: 'flat',
      licensedSeats: null,
      snappedToFlat: false,
      breakEvenSeats: breakEven,
    };
  }
  if (seats !== null && Number.isFinite(seats) && seats >= breakEven) {
    return {
      billingMode: 'flat',
      licensedSeats: null,
      snappedToFlat: true,
      breakEvenSeats: breakEven,
    };
  }
  return {
    billingMode: 'per_seat',
    licensedSeats: seats,
    snappedToFlat: false,
    breakEvenSeats: breakEven,
  };
}

function scaledCap(seats: number, perSeat: number | null, flat: number | null): number | null {
  if (perSeat === null) return flat;
  const scaled = seats * perSeat;
  return flat === null ? scaled : Math.min(scaled, flat);
}

/**
 * Resolves the effective resource pools for `row` under `(mode, seats)` while keeping
 * every boolean feature capability untouched (strict capability separation: a 1-seat paid
 * org retains 100% of its tier's capabilities).
 */
export function resolveTierPool<E extends ScalablePool>(
  row: BillingTierRow<E>,
  mode: PlanBillingMode,
  seats: number | null,
): ResolvedTierPool<E> {
  const billing = normalizeBilling(row, mode, seats);
  if (
    billing.billingMode !== 'per_seat' ||
    billing.licensedSeats === null ||
    !Number.isSafeInteger(billing.licensedSeats) ||
    billing.licensedSeats < 1
  ) {
    return { billing, entitlements: { ...row.entitlements } };
  }
  const n = billing.licensedSeats;
  return {
    billing,
    entitlements: {
      ...row.entitlements,
      maxMembers: n,
      maxStorageBytes: scaledCap(n, row.perSeatStorageBytes, row.entitlements.maxStorageBytes),
      workspaceMailPerMonth: scaledCap(
        n,
        row.perSeatMailPerMonth,
        row.entitlements.workspaceMailPerMonth,
      ),
      formSubmissionsPerMonth: scaledCap(
        n,
        row.perSeatFormsPerMonth,
        row.entitlements.formSubmissionsPerMonth,
      ),
    },
  };
}
