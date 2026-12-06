/** The words for the plans of the organizations: the names of the tiers. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Tier } from './plan-types.ts';

const TIER_NAMES: Record<Tier, () => string> = {
  free: m.plan_tier_free,
  edu: m.plan_tier_edu,
  team: m.plan_tier_team,
  enterprise: m.plan_tier_enterprise,
};

/** The name of the tier, as the reader's language has it. */
export function tierName(tier: Tier): string {
  return TIER_NAMES[tier]();
}
