/**
 * The plans of the organizations in memory: the 6 tiers as `0001_baseline.sql` seeds
 * them, every organization on FREE flat until an operator sets another. The memory backend
 * bounds nobody by a plan (`enforced` false), while matching the server's Auto-Snap
 * Pricing Invariant, per-seat pool math, and grant validation.
 */
import {
  allowsAlphaEarlyAdopter,
  normalizeBilling,
  resolveTierPool,
  supportsPerSeat,
} from '../../logic/plan-billing.ts';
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
  type TierEntitlements,
} from '../plan-types.ts';

import { sharedOrgsOf } from './privacy.ts';
import { fail } from './refuse.ts';
import { LIMITS } from './shapes.ts';
import type { World } from './world.ts';

const MIB = 1024 ** 2;
const GIB = 1024 ** 3;
const TIB = 1024 ** 4;

const BASE_FLAGS: EntitlementsView = {
  maxMembers: null,
  maxStorageBytes: null,
  maxFileBytes: 5 * GIB,
  formSubmissionsPerMonth: null,
  workspaceMailPerMonth: null,
  canRequireSso: false,
  maxApiTokensPerMember: null,
  maxOrgWebhooks: 0,
  canHideFormBadge: false,
  canExportAuditLog: false,
  trashRetentionDays: null,
  canUseByokEmbeddings: false,
  canUseHostedEmbeddings: false,
  canEnforcePrivateEmbeddings: false,
  canUseHwpRag: false,
  canEditHwpStudio: false,
  canIngestDoiArxiv: false,
  canUseFsrs: false,
  canSealRevisions: false,
  canUseBoardAutomations: false,
  canUseOrgWebhooks: false,
  canManageEnterprisePolicies: false,
};

const FLAT_ONLY = {
  perSeatBreakEvenSeats: null,
  perSeatStorageBytes: null,
  perSeatMailPerMonth: null,
  perSeatFormsPerMonth: null,
} as const;

function ent(patch: Partial<EntitlementsView>): EntitlementsView {
  return { ...BASE_FLAGS, ...patch };
}

/** Seeded 6-tier catalog mirroring `entitlement_tiers` in `0001_baseline.sql`. */
export const MEMORY_TIER_CATALOG: readonly TierEntitlements[] = [
  {
    tier: 'free',
    ...FLAT_ONLY,
    entitlements: ent({
      maxMembers: 3,
      maxStorageBytes: 2 * GIB,
      maxFileBytes: 50 * MIB,
      formSubmissionsPerMonth: 200,
      workspaceMailPerMonth: 300,
      maxApiTokensPerMember: 1,
      trashRetentionDays: 7,
    }),
  },
  {
    tier: 'edu',
    ...FLAT_ONLY,
    entitlements: ent({
      maxMembers: 5,
      maxStorageBytes: 10 * GIB,
      maxFileBytes: 250 * MIB,
      formSubmissionsPerMonth: 1_000,
      workspaceMailPerMonth: 1_000,
      maxApiTokensPerMember: 2,
      trashRetentionDays: 14,
      canUseByokEmbeddings: true,
      canUseHwpRag: true,
      canIngestDoiArxiv: true,
      canUseFsrs: true,
    }),
  },
  {
    tier: 'edu_pro',
    perSeatBreakEvenSeats: 7,
    perSeatStorageBytes: 40 * GIB,
    perSeatMailPerMonth: 1_500,
    perSeatFormsPerMonth: 1_500,
    entitlements: ent({
      maxStorageBytes: 300 * GIB,
      formSubmissionsPerMonth: 10_000,
      workspaceMailPerMonth: 10_000,
      canHideFormBadge: true,
      canExportAuditLog: true,
      trashRetentionDays: 180,
      canUseByokEmbeddings: true,
      canUseHostedEmbeddings: true,
      canUseHwpRag: true,
      canEditHwpStudio: true,
      canIngestDoiArxiv: true,
      canUseFsrs: true,
      canSealRevisions: true,
    }),
  },
  {
    tier: 'team',
    perSeatBreakEvenSeats: 5,
    perSeatStorageBytes: 50 * GIB,
    perSeatMailPerMonth: 2_500,
    perSeatFormsPerMonth: 2_500,
    entitlements: ent({
      maxStorageBytes: 500 * GIB,
      formSubmissionsPerMonth: 20_000,
      workspaceMailPerMonth: 20_000,
      maxOrgWebhooks: null,
      canHideFormBadge: true,
      trashRetentionDays: 90,
      canUseByokEmbeddings: true,
      canUseHostedEmbeddings: true,
      canUseHwpRag: true,
      canEditHwpStudio: true,
      canIngestDoiArxiv: true,
      canUseFsrs: true,
      canUseBoardAutomations: true,
      canUseOrgWebhooks: true,
    }),
  },
  {
    tier: 'team_pro',
    perSeatBreakEvenSeats: 6,
    perSeatStorageBytes: 120 * GIB,
    perSeatMailPerMonth: 6_000,
    perSeatFormsPerMonth: 6_000,
    entitlements: ent({
      maxStorageBytes: TIB,
      formSubmissionsPerMonth: 50_000,
      workspaceMailPerMonth: 50_000,
      canRequireSso: true,
      maxOrgWebhooks: null,
      canHideFormBadge: true,
      canExportAuditLog: true,
      trashRetentionDays: 365,
      canUseByokEmbeddings: true,
      canUseHostedEmbeddings: true,
      canUseHwpRag: true,
      canEditHwpStudio: true,
      canIngestDoiArxiv: true,
      canUseFsrs: true,
      canSealRevisions: true,
      canUseBoardAutomations: true,
      canUseOrgWebhooks: true,
    }),
  },
  {
    tier: 'enterprise',
    ...FLAT_ONLY,
    entitlements: ent({
      maxStorageBytes: 3 * TIB,
      canRequireSso: true,
      maxOrgWebhooks: null,
      canHideFormBadge: true,
      canExportAuditLog: true,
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
    }),
  },
];

function tierRowOf(tier: Tier): TierEntitlements {
  const row = MEMORY_TIER_CATALOG.find((each) => each.tier === tier);
  if (!row) throw new Error(`missing memory tier row: ${tier}`);
  return row;
}

function cloneCatalog(): TierEntitlements[] {
  return MEMORY_TIER_CATALOG.map((row) => ({ ...row, entitlements: { ...row.entitlements } }));
}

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
  const scaled = resolveTierPool(
    tierRowOf(plan.tier),
    plan.billingMode,
    plan.licensedSeats,
  ).entitlements;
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
    !allowsAlphaEarlyAdopter(tierRowOf(request.tier))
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
    ? (request.tier ?? (allowsAlphaEarlyAdopter(tierRowOf(plan.tier)) ? plan.tier : 'team'))
    : (request.tier ?? plan.tier);
  const nextRow = tierRowOf(nextTier);

  let nextBillingMode: BillingMode = 'flat';
  let nextSeats: number | null = null;
  if (request.billingMode !== null) {
    if (request.billingMode === 'per_seat') {
      if (!supportsPerSeat(nextRow)) {
        fail(400, `per-seat billing is not available on ${nextTier}`, { field: 'billingMode' });
      }
      if (
        request.licensedSeats === null ||
        !Number.isSafeInteger(request.licensedSeats) ||
        request.licensedSeats < 1
      ) {
        fail(400, 'licensedSeats must be a positive integer', { field: 'licensedSeats' });
      }
      const snapped = normalizeBilling(nextRow, 'per_seat', request.licensedSeats);
      nextBillingMode = snapped.billingMode;
      nextSeats = snapped.licensedSeats;
    }
  } else if (nextTier === plan.tier && plan.billingMode === 'per_seat') {
    const snapped = normalizeBilling(nextRow, 'per_seat', plan.licensedSeats);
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
  return {
    enforced: false,
    tier: plan.tier,
    billingMode: plan.billingMode,
    licensedSeats: plan.licensedSeats,
    entitlements: { ...UNBOUNDED },
    usage: { members, storageBytes: 0, formSubmissions: 0, workspaceMail: 0 },
    period: `${String(year)}-${String(month + 1).padStart(2, '0')}`,
    resetsAt: Date.UTC(year, month + 1, 1),
    tiers: cloneCatalog(),
    canRequestEdu: plan.tier === 'free',
    eduVerifiedAt: null,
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
