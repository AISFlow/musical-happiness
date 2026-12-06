/**
 * The plans of the organizations in memory: the tiers as the server's baseline seeds
 * them, every organization on FREE until an operator sets another. The memory backend
 * bounds nobody by a plan, as a server with the plans off (`enforced` false): it reads
 * and sets them, and counts only the members.
 */
import {
  NO_OVERRIDES,
  type EntitlementGrantRequest,
  type EntitlementOverrides,
  type EntitlementsView,
  type OperatorOrgEntitlements,
  type OrgUsage,
  type Tier,
} from '../plan-types.ts';

import { sharedOrgsOf } from './privacy.ts';
import { fail } from './refuse.ts';
import type { World } from './world.ts';

const MIB = 1024 ** 2;
const GIB = 1024 ** 3;

/** What each tier grants, as `entitlement_tiers` has it. */
const TIER_VALUES: Record<Tier, EntitlementsView> = {
  free: {
    maxMembers: 7,
    maxStorageBytes: 2 * GIB,
    maxFileBytes: 100 * MIB,
    formSubmissionsPerMonth: 100,
    workspaceMailPerMonth: 200,
    canRequireSso: false,
    maxApiTokensPerMember: 1,
    maxOrgWebhooks: 1,
  },
  edu: {
    maxMembers: 50,
    maxStorageBytes: 20 * GIB,
    maxFileBytes: 500 * MIB,
    formSubmissionsPerMonth: 2000,
    workspaceMailPerMonth: 2000,
    canRequireSso: false,
    maxApiTokensPerMember: 2,
    maxOrgWebhooks: 2,
  },
  team: {
    maxMembers: 50,
    maxStorageBytes: 100 * GIB,
    maxFileBytes: GIB,
    formSubmissionsPerMonth: 10_000,
    workspaceMailPerMonth: 15_000,
    canRequireSso: false,
    maxApiTokensPerMember: null,
    maxOrgWebhooks: null,
  },
  enterprise: {
    maxMembers: 1000,
    maxStorageBytes: 500 * GIB,
    maxFileBytes: 5 * GIB,
    formSubmissionsPerMonth: 100_000,
    workspaceMailPerMonth: 100_000,
    canRequireSso: true,
    maxApiTokensPerMember: null,
    maxOrgWebhooks: null,
  },
};

interface MemoryPlan {
  tier: Tier;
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

/** What `plan` lets its organization use: each override in place of its tier's value. */
function resolved(plan: MemoryPlan): EntitlementsView {
  const tier = TIER_VALUES[plan.tier];
  const { overrides } = plan;
  return {
    maxMembers: overrides.maxMembers ?? tier.maxMembers,
    maxStorageBytes: overrides.maxStorageBytes ?? tier.maxStorageBytes,
    maxFileBytes: overrides.maxFileBytes ?? tier.maxFileBytes,
    formSubmissionsPerMonth: overrides.formSubmissionsPerMonth ?? tier.formSubmissionsPerMonth,
    workspaceMailPerMonth: overrides.workspaceMailPerMonth ?? tier.workspaceMailPerMonth,
    canRequireSso: overrides.canRequireSso ?? tier.canRequireSso,
    maxApiTokensPerMember: overrides.maxApiTokensPerMember ?? tier.maxApiTokensPerMember,
    maxOrgWebhooks: overrides.maxOrgWebhooks ?? tier.maxOrgWebhooks,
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
  };
}

/**
 * Sets the plan of `orgId` as the server does: an early adopter of the alpha is on
 * TEAM and on no other tier asked for, and an override is a whole number, of at least
 * one member.
 */
export function grantPlan(
  world: World,
  org: { id: string; name: string },
  request: EntitlementGrantRequest,
  actorId: string,
): OperatorOrgEntitlements {
  if (request.alphaEarlyAdopter && request.tier && request.tier !== 'team') {
    fail(400, 'an early adopter of the alpha is on TEAM', { field: 'alphaEarlyAdopter' });
  }
  for (const [name, value] of Object.entries(request.overrides)) {
    if (typeof value !== 'number') continue;
    if (!Number.isSafeInteger(value) || value < (name === 'maxMembers' ? 1 : 0)) {
      fail(400, `the override of ${name} is out of range`, { field: 'overrides' });
    }
  }
  const plan = planOf(world, org.id);
  plan.tier = request.alphaEarlyAdopter ? 'team' : (request.tier ?? plan.tier);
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
    entitlements: resolved(plan),
    usage: { members, storageBytes: 0, formSubmissions: 0, workspaceMail: 0 },
    period: `${String(year)}-${String(month + 1).padStart(2, '0')}`,
    resetsAt: Date.UTC(year, month + 1, 1),
  };
}
