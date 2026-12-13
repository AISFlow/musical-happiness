/**
 * Pure input parsing helpers for plan billing UI forms.
 *
 * All tier eligibility flags (`supportsPerSeat`, `allowsAlphaEarlyAdopter`),
 * Auto-Snap normalization, and per-seat pool scaling are owned exclusively by
 * the server (`POST /org/{orgId}/plan-quote`, `POST /operator/plan-quote`).
 */

/** Orthogonal billing mode supported by the server's entitlement model. */
export type PlanBillingMode = 'flat' | 'per_seat';

/**
 * Parses a positive whole-number seat count from user input.
 * Returns `null` for blank, non-numeric, zero, negative, or unsafe integer inputs.
 */
export function parsePositiveSeats(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  return Number.isSafeInteger(value) && value >= 1 ? value : null;
}
