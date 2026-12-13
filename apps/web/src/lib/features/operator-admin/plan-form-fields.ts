/** Override field tables and pure form validation/error helpers for `PlanForm.svelte`. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';
import { NO_OVERRIDES, type EntitlementOverrides } from '$lib/state/plan-types.ts';
import { CAPABILITY_NAMES } from '$lib/state/plan-words.ts';

import { operatorErrorMessage } from './operator-export.ts';

export const PLAN_NUMBER_OVERRIDES = [
  ['maxMembers', CAPABILITY_NAMES.maxMembers],
  ['maxStorageBytes', m.operator_plans_cap_storage],
  ['maxFileBytes', m.operator_plans_cap_file],
  ['formSubmissionsPerMonth', m.operator_plans_cap_forms],
  ['workspaceMailPerMonth', m.operator_plans_cap_mail],
  ['trashRetentionDays', m.operator_plans_cap_trash_retention],
  ['maxApiTokensPerMember', CAPABILITY_NAMES.maxApiTokensPerMember],
  ['maxOrgWebhooks', CAPABILITY_NAMES.maxOrgWebhooks],
] as const;

export type PlanNumberKey = (typeof PLAN_NUMBER_OVERRIDES)[number][0];
export type PlanFlagChoice = 'tier' | 'yes' | 'no';

export const PLAN_FLAG_OVERRIDES = [
  ['canRequireSso', 'sso', CAPABILITY_NAMES.canRequireSso],
  ['canHideFormBadge', 'hideFormBadge', CAPABILITY_NAMES.canHideFormBadge],
  ['canExportAuditLog', 'exportAuditLog', CAPABILITY_NAMES.canExportAuditLog],
  ['canUseBoardAutomations', 'boardAutomations', CAPABILITY_NAMES.canUseBoardAutomations],
  ['canUseOrgWebhooks', 'orgWebhooksFlag', CAPABILITY_NAMES.canUseOrgWebhooks],
  [
    'canManageEnterprisePolicies',
    'enterprisePolicies',
    CAPABILITY_NAMES.canManageEnterprisePolicies,
  ],
  ['canUseByokEmbeddings', 'byokEmbeddings', CAPABILITY_NAMES.canUseByokEmbeddings],
  ['canUseHostedEmbeddings', 'hostedEmbeddings', CAPABILITY_NAMES.canUseHostedEmbeddings],
  [
    'canEnforcePrivateEmbeddings',
    'privateEmbeddings',
    CAPABILITY_NAMES.canEnforcePrivateEmbeddings,
  ],
  ['canUseHwpRag', 'hwpRag', CAPABILITY_NAMES.canUseHwpRag],
  ['canEditHwpStudio', 'hwpStudio', CAPABILITY_NAMES.canEditHwpStudio],
  ['canIngestDoiArxiv', 'doiArxiv', CAPABILITY_NAMES.canIngestDoiArxiv],
  ['canUseFsrs', 'fsrs', CAPABILITY_NAMES.canUseFsrs],
  ['canSealRevisions', 'sealRevisions', CAPABILITY_NAMES.canSealRevisions],
] as const;

export type PlanFlagKey = (typeof PLAN_FLAG_OVERRIDES)[number][0];

/** Parses numeric and boolean override inputs; returns `undefined` if any numeric override is invalid. */
export function parsePlanOverrides(
  numbers: Record<PlanNumberKey, string>,
  flags: Record<PlanFlagKey, PlanFlagChoice>,
): EntitlementOverrides | undefined {
  const overrides: EntitlementOverrides = { ...NO_OVERRIDES };
  for (const [key] of PLAN_NUMBER_OVERRIDES) {
    const text = numbers[key].trim();
    if (text === '') continue;
    const value = Number(text);
    if (!/^\d+$/.test(text) || !Number.isSafeInteger(value)) return undefined;
    if ((key === 'maxMembers' || key === 'trashRetentionDays') && value < 1) return undefined;
    overrides[key] = value;
  }
  for (const [key] of PLAN_FLAG_OVERRIDES) {
    const choice = flags[key];
    overrides[key] = choice === 'tier' ? null : choice === 'yes';
  }
  return overrides;
}

/** Formats an operator plan grant or quote error for display. */
export function planFormProblemOf(error: unknown): string {
  if (isBackendError(error) && error.status === 400) {
    if (error.refusalAt('/alphaEarlyAdopter')) return m.operator_plans_alpha_team();
    if (error.refusalAt('/licensedSeats') || error.refusalAt('/seats')) {
      return m.operator_plans_seats_invalid();
    }
    if (error.refusalAt('/billingMode')) return m.operator_plans_invalid();
    const refusal = error.refusalAt('/reason');
    if (refusal) {
      return refusal.reason === 'required'
        ? m.operator_reason_required()
        : m.operator_err_validation();
    }
    return m.operator_plans_invalid();
  }
  return operatorErrorMessage(error);
}
