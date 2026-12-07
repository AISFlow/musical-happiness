/**
 * The words for the plans of the organizations: the names of the tiers, billing modes,
 * retention periods, and capabilities, and a limit as it is read.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { BillingMode, EntitlementsView, Tier } from './plan-types.ts';

const TIER_NAMES: Record<Tier, () => string> = {
  free: m.plan_tier_free,
  edu: m.plan_tier_edu,
  edu_pro: m.plan_tier_edu_pro,
  team: m.plan_tier_team,
  team_pro: m.plan_tier_team_pro,
  enterprise: m.plan_tier_enterprise,
};

/** The name of the tier, as the reader's language has it. */
export function tierName(tier: Tier): string {
  return TIER_NAMES[tier]();
}

const BILLING_MODE_NAMES: Record<BillingMode, () => string> = {
  flat: m.plan_billing_flat,
  per_seat: m.plan_billing_per_seat,
};

/** The name of a billing mode (`flat` or `per_seat`). */
export function billingModeName(mode: BillingMode): string {
  return BILLING_MODE_NAMES[mode]();
}

/** Human-readable billing summary (`Flat-rate` or `Per-seat (N seats)`). */
export function billingSummary(
  mode: BillingMode,
  seats: number | null,
  counts: Intl.NumberFormat,
): string {
  if (mode === 'per_seat' && seats !== null) {
    return m.plan_billing_per_seat_count({ seats: counts.format(seats) });
  }
  return m.plan_billing_flat();
}

/** Trash retention days as human-readable text (`N days` or `Indefinite`). */
export function retentionText(days: number | null, counts: Intl.NumberFormat): string {
  return days === null ? m.org_usage_indefinite() : m.org_usage_days({ days: counts.format(days) });
}

/** The name of each capability a plan grants or bounds. */
export const CAPABILITY_NAMES: Record<keyof EntitlementsView, () => string> = {
  maxMembers: m.org_usage_members,
  maxStorageBytes: m.org_usage_storage,
  maxFileBytes: m.org_usage_file,
  formSubmissionsPerMonth: m.org_usage_forms,
  workspaceMailPerMonth: m.org_usage_mail,
  maxApiTokensPerMember: m.org_usage_tokens,
  maxOrgWebhooks: m.org_usage_webhooks,
  trashRetentionDays: m.org_usage_trash_retention,
  canRequireSso: m.org_usage_sso,
  canHideFormBadge: m.org_usage_hide_form_badge,
  canExportAuditLog: m.org_usage_export_audit,
  canUseByokEmbeddings: m.org_usage_byok_embeddings,
  canUseHostedEmbeddings: m.org_usage_hosted_embeddings,
  canEnforcePrivateEmbeddings: m.org_usage_private_embeddings,
  canUseHwpRag: m.org_usage_hwp_rag,
  canEditHwpStudio: m.org_usage_hwp_studio,
  canIngestDoiArxiv: m.org_usage_doi_arxiv,
  canUseFsrs: m.org_usage_fsrs,
  canSealRevisions: m.org_usage_seal_revisions,
  canUseBoardAutomations: m.org_usage_board_automations,
  canUseOrgWebhooks: m.org_usage_org_webhooks_flag,
  canManageEnterprisePolicies: m.org_usage_enterprise_policies,
};

/** A limit as it is read: `format`ted, or that there is none (`null`). */
export function limitText(value: number | null, format: (value: number) => string): string {
  return value === null ? m.org_usage_unlimited() : format(value);
}
