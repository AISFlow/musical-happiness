/**
 * The words for the plans of the organizations: the names of the tiers and of what a
 * plan bounds, and a limit as it is read.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { EntitlementsView, Tier } from './plan-types.ts';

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

/** The name of each thing a plan bounds that the screens show (webhooks: none yet). */
export const CAPABILITY_NAMES: Record<
  Exclude<keyof EntitlementsView, 'maxOrgWebhooks'>,
  () => string
> = {
  maxMembers: m.org_usage_members,
  maxStorageBytes: m.org_usage_storage,
  maxFileBytes: m.org_usage_file,
  formSubmissionsPerMonth: m.org_usage_forms,
  workspaceMailPerMonth: m.org_usage_mail,
  maxApiTokensPerMember: m.org_usage_tokens,
  canRequireSso: m.org_usage_sso,
  canEditHwpStudio: m.org_usage_hwp_studio,
};

/** A limit as it is read: `format`ted, or that there is none (`null`). */
export function limitText(value: number | null, format: (value: number) => string): string {
  return value === null ? m.org_usage_unlimited() : format(value);
}
