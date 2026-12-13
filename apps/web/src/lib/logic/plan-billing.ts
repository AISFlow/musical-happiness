/**
 * Pure input parsing helpers for plan billing UI forms.
 *
 * All tier eligibility flags (`supportsPerSeat`, `allowsAlphaEarlyAdopter`),
 * Auto-Snap normalization, and per-seat pool scaling are owned exclusively by
 * the server (`POST /org/{orgId}/plan-quote`, `POST /operator/plan-quote`).
 */

/** Maximum seat count accepted by the server (`i32::MAX`). */
export const MAX_SEATS = 2_147_483_647;

/**
 * Parses a positive whole-number seat count within `1..=MAX_SEATS` from user input.
 * Returns `null` for blank, non-numeric, zero, negative, or out-of-range integer inputs.
 */
export function parsePositiveSeats(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  return Number.isSafeInteger(value) && value >= 1 && value <= MAX_SEATS ? value : null;
}
