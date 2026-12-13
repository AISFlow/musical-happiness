/**
 * The plans of the organizations in memory: the 6 tiers as `0001_baseline.sql` seeds
 * them, every organization on FREE flat until an operator sets another. The memory backend
 * bounds nobody by a plan (`enforced` false), while matching the server's Auto-Snap
 * Pricing Invariant, per-seat pool math, and grant validation.
 */
import {
  BILLING_MODES,
  NO_OVERRIDES,
  TIERS,
  type BillingMode,
  type EntitlementGrantRequest,
  type EntitlementOverrides,
  type EntitlementsView,
  type OperatorOrgEntitlements,
  type OperatorProductStats,
  type OrgUsage,
  type Tier,
} from '../plan-types.ts';

import {
  cloneCatalog,
  computeMemoryMeters,
  MEMORY_TIER_CATALOG,
  normalizeMemoryBilling,
  quoteMemoryPlan,
  tierRowOf,
} from './plan-catalog.ts';
import { sharedOrgsOf } from './privacy.ts';
import { fail } from './refuse.ts';
import { LIMITS } from './shapes.ts';
import type { World } from './world.ts';

export { MEMORY_TIER_CATALOG, quoteMemoryPlan };

interface MemoryPlan {
  tier: Tier;
  billingMode: BillingMode;
  licensedSeats: number | null;
  alphaEarlyAdopter: boolean;
  overrides: EntitlementOverrides;
  grantedBy: string | null;
  grantedAt: number;
  reason: string;
}

const plans = new WeakMap<World, Map<string, MemoryPlan>>();

function planOf(world: World, orgId: string): MemoryPlan {
  let kept = plans.get(world);
  if (!kept) {
    kept = new Map();
    plans.set(world, kept);
  }
  let plan = kept.get(orgId);
  if (!plan) {
    plan = {
      tier: 'free',
      billingMode: 'flat',
      licensedSeats: null,
      alphaEarlyAdopter: false,
      overrides: { ...NO_OVERRIDES },
      grantedBy: null,
      grantedAt: world.now(),
      reason: '',
    };
    kept.set(orgId, plan);
  }
  return plan;
}

/** What `plan` lets its organization use: per-seat scaling then overrides. */
function resolved(plan: MemoryPlan): EntitlementsView {
  const scaled = quoteMemoryPlan({
    tier: plan.tier,
    billingMode: plan.billingMode,
    ...(plan.billingMode === 'per_seat' ? { seats: plan.licensedSeats } : {}),
  }).entitlements;
  const ov = plan.overrides;
  return {
    maxMembers: ov.maxMembers ?? scaled.maxMembers,
    maxStorageBytes: ov.maxStorageBytes ?? scaled.maxStorageBytes,
    maxFileBytes: ov.maxFileBytes ?? scaled.maxFileBytes,
    formSubmissionsPerMonth: ov.formSubmissionsPerMonth ?? scaled.formSubmissionsPerMonth,
    workspaceMailPerMonth: ov.workspaceMailPerMonth ?? scaled.workspaceMailPerMonth,
    canRequireSso: ov.canRequireSso ?? scaled.canRequireSso,
    maxApiTokensPerMember: ov.maxApiTokensPerMember ?? scaled.maxApiTokensPerMember,
    maxOrgWebhooks: ov.maxOrgWebhooks ?? scaled.maxOrgWebhooks,
    canHideFormBadge: ov.canHideFormBadge ?? scaled.canHideFormBadge,
    canExportAuditLog: ov.canExportAuditLog ?? scaled.canExportAuditLog,
    trashRetentionDays: ov.trashRetentionDays ?? scaled.trashRetentionDays,
    canUseByokEmbeddings: ov.canUseByokEmbeddings ?? scaled.canUseByokEmbeddings,
    canUseHostedEmbeddings: ov.canUseHostedEmbeddings ?? scaled.canUseHostedEmbeddings,
    canEnforcePrivateEmbeddings:
      ov.canEnforcePrivateEmbeddings ?? scaled.canEnforcePrivateEmbeddings,
    canUseHwpRag: ov.canUseHwpRag ?? scaled.canUseHwpRag,
    canEditHwpStudio: ov.canEditHwpStudio ?? scaled.canEditHwpStudio,
    canIngestDoiArxiv: ov.canIngestDoiArxiv ?? scaled.canIngestDoiArxiv,
    canUseFsrs: ov.canUseFsrs ?? scaled.canUseFsrs,
    canSealRevisions: ov.canSealRevisions ?? scaled.canSealRevisions,
    canUseBoardAutomations: ov.canUseBoardAutomations ?? scaled.canUseBoardAutomations,
    canUseOrgWebhooks: ov.canUseOrgWebhooks ?? scaled.canUseOrgWebhooks,
    canManageEnterprisePolicies:
      ov.canManageEnterprisePolicies ?? scaled.canManageEnterprisePolicies,
  };
}

/** The shared organization `orgId`, which some account works in; 404 for none. */
export function sharedOrgOf(world: World, orgId: string): { id: string; name: string } {
  for (const user of world.users.values()) {
    const found = sharedOrgsOf(world, user.id).find((org) => org.id === orgId.trim());
    if (found) return found;
  }
  return fail(404, 'no such shared organization');
}

/** The plan of the organization `orgId`, named `name`, as its operator reads it. */
export function operatorPlan(world: World, orgId: string, name: string): OperatorOrgEntitlements {
  const plan = planOf(world, orgId);
  return {
    orgId,
    name,
    ...plan,
    overrides: { ...plan.overrides },
    entitlements: resolved(plan),
    tiers: cloneCatalog(),
  };
}

/** What an organization may use where the plans are off: the memory backend's limits. */
const UNBOUNDED: EntitlementsView = {
  maxMembers: null,
  maxStorageBytes: null,
  maxFileBytes: LIMITS.fileBytes,
  formSubmissionsPerMonth: null,
  workspaceMailPerMonth: null,
  canRequireSso: true,
  maxApiTokensPerMember: null,
  maxOrgWebhooks: null,
  canHideFormBadge: true,
  canExportAuditLog: true,
  trashRetentionDays: null,
  canUseByokEmbeddings: true,
  canUseHostedEmbeddings: true,
  canEnforcePrivateEmbeddings: true,
  canUseHwpRag: true,
  canEditHwpStudio: true,
  canIngestDoiArxiv: true,
  canUseFsrs: true,
  canSealRevisions: true,
  canUseBoardAutomations: true,
  canUseOrgWebhooks: true,
  canManageEnterprisePolicies: true,
};

const GRANT_MEMBERS = new Set([
  'tier',
  'billingMode',
  'licensedSeats',
  'alphaEarlyAdopter',
  'overrides',
  'reason',
]);

interface GrantRead {
  tier: Tier | null;
  billingMode: BillingMode | null;
  licensedSeats: number | null;
  alphaEarlyAdopter: boolean;
  overrides: EntitlementOverrides;
  reason: string;
}

/** Reads and checks an operator grant body as the server does. */
export function grantRequestOf(request: EntitlementGrantRequest): GrantRead {
  const unknown = (keys: string[], known: (key: string) => boolean) =>
    keys.some((key) => !known(key));
  const overrides = request.overrides ?? {};
  if (
    unknown(Object.keys(request), (key) => GRANT_MEMBERS.has(key)) ||
    unknown(Object.keys(overrides), (key) => key in NO_OVERRIDES) ||
    (request.tier !== undefined && request.tier !== null && !TIERS.includes(request.tier)) ||
    (request.billingMode !== undefined &&
      request.billingMode !== null &&
      !BILLING_MODES.includes(request.billingMode))
  ) {
    fail(400, 'the body is no grant of a plan');
  }
  return {
    tier: request.tier ?? null,
    billingMode: request.billingMode ?? null,
    licensedSeats: request.licensedSeats ?? null,
    alphaEarlyAdopter: request.alphaEarlyAdopter ?? false,
    overrides: { ...NO_OVERRIDES, ...overrides },
    reason: request.reason,
  };
}

/** Sets the plan of `orgId` as the server does, including Auto-Snap Pricing Invariant. */
export function grantPlan(
  world: World,
  org: { id: string; name: string },
  request: GrantRead,
  actorId: string,
): OperatorOrgEntitlements {
  if (
    request.alphaEarlyAdopter &&
    request.tier &&
    !tierRowOf(request.tier).allowsAlphaEarlyAdopter
  ) {
    fail(400, 'alpha early adopter must be on EDU_PRO, TEAM, or TEAM_PRO', {
      field: 'alphaEarlyAdopter',
    });
  }
  if (
    (request.billingMode === null || request.billingMode === 'flat') &&
    request.licensedSeats !== null
  ) {
    fail(400, 'licensedSeats requires billingMode to be per_seat', { field: 'licensedSeats' });
  }
  for (const [name, value] of Object.entries(request.overrides)) {
    if (typeof value !== 'number') continue;
    const min = name === 'maxMembers' || name === 'trashRetentionDays' ? 1 : 0;
    if (!Number.isSafeInteger(value) || value < min) {
      fail(400, `the override of ${name} is out of range`, { field: 'overrides' });
    }
  }
  const plan = planOf(world, org.id);
  const nextTier: Tier = request.alphaEarlyAdopter
    ? (request.tier ?? (tierRowOf(plan.tier).allowsAlphaEarlyAdopter ? plan.tier : 'team'))
    : (request.tier ?? plan.tier);
  const nextRow = tierRowOf(nextTier);

  let nextBillingMode: BillingMode = 'flat';
  let nextSeats: number | null = null;
  if (request.billingMode !== null) {
    if (request.billingMode === 'per_seat') {
      if (!nextRow.supportsPerSeat) {
        fail(400, `per-seat billing is not available on ${nextTier}`, { field: 'billingMode' });
      }
      if (
        request.licensedSeats === null ||
        !Number.isSafeInteger(request.licensedSeats) ||
        request.licensedSeats < 1
      ) {
        fail(400, 'licensedSeats must be a positive integer', { field: 'licensedSeats' });
      }
      const snapped = normalizeMemoryBilling(nextRow, 'per_seat', request.licensedSeats);
      nextBillingMode = snapped.billingMode;
      nextSeats = snapped.licensedSeats;
    }
  } else if (nextTier === plan.tier && plan.billingMode === 'per_seat') {
    const snapped = normalizeMemoryBilling(nextRow, 'per_seat', plan.licensedSeats);
    nextBillingMode = snapped.billingMode;
    nextSeats = snapped.licensedSeats;
  }

  plan.tier = nextTier;
  plan.billingMode = nextBillingMode;
  plan.licensedSeats = nextSeats;
  plan.alphaEarlyAdopter = request.alphaEarlyAdopter;
  plan.overrides = { ...NO_OVERRIDES, ...request.overrides };
  plan.grantedBy = actorId;
  plan.grantedAt = world.now();
  plan.reason = request.reason.trim();
  return operatorPlan(world, org.id, org.name);
}

/** The plan of `orgId` and what it used: `members` of them, nothing counted else. */
export function usageOf(world: World, orgId: string, members: number): OrgUsage {
  const now = new Date(world.now());
  const year = now.getUTCFullYear();
  const month = now.getUTCMonth();
  const plan = planOf(world, orgId);
  const entitlements = { ...UNBOUNDED };
  const usage = { members, storageBytes: 0, formSubmissions: 0, workspaceMail: 0 };
  const canRequestEdu = plan.tier === 'free';
  return {
    enforced: false,
    tier: plan.tier,
    billingMode: plan.billingMode,
    licensedSeats: plan.licensedSeats,
    entitlements,
    usage,
    meters: computeMemoryMeters(entitlements, usage),
    period: `${String(year)}-${String(month + 1).padStart(2, '0')}`,
    resetsAt: Date.UTC(year, month + 1, 1),
    tiers: cloneCatalog(),
    canRequestEdu,
    eduVerifiedAt: null,
    eduStatus: canRequestEdu ? 'requestable' : 'none',
  };
}

/** De-identified daily product stats for the memory operator console (suppressed below k = 5). */
export function productStatsOf(world: World, days = 30): OperatorProductStats {
  const clamped = Math.min(90, Math.max(1, Math.trunc(days)));
  const day = new Date(world.now()).toISOString().slice(0, 10);
  return {
    days: clamped,
    suppressionThreshold: 5,
    rows: [
      { day, metric: 'orgs_by_tier', bucket: 'free', count: null },
      { day, metric: 'storage_utilization', bucket: '0_25', count: null },
      { day, metric: 'forms_utilization', bucket: '0_25', count: null },
      { day, metric: 'mail_utilization', bucket: '0_25', count: null },
    ],
  };
}
