/**
 * The plans of the organizations in `/admin` and on the organization's page: the
 * in-memory endpoints set a plan with its reason as the server does and record it, the
 * tab's store drops an answer of an organization named before, and the organization's
 * administrators read the plan the operator set.
 */
import { describe, expect, it } from 'vitest';

import type { OperatorAdminApi } from '$lib/state/compliance-types.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { MemoryOrganizations } from '$lib/state/memory/organizations.ts';
import { sharedOrgsOf } from '$lib/state/memory/privacy.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
import { LIMITS } from '$lib/state/memory/shapes.ts';
import {
  NO_OVERRIDES,
  type EntitlementGrantRequest,
  type OperatorOrgEntitlements,
} from '$lib/state/plan-types.ts';
import { BackendError } from '$lib/state/problems.ts';

async function setup() {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  world.passwordConfirmedAt.set(readerId, world.now());
  ensureSeedComplianceLogs(world, readerId);
  // Made first, as the app makes it: it names the workspace's organization.
  const organizations = new MemoryOrganizations(world, readerId);
  const api = new MemoryOperatorAdmin(world, readerId);
  const store = new OperatorAdminStore(api);
  await store.load();
  const [org] = sharedOrgsOf(world, readerId);
  if (!org) throw new Error('the seed has a shared organization');
  return { world, readerId, api, store, organizations, orgId: org.id };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

describe('the plans of the organizations', () => {
  it('reads FREE, sets the alpha on TEAM with a reason, and records it', async () => {
    const { world, store, organizations, orgId, readerId } = await setup();
    await store.plans.load(orgId);
    expect(store.plans.plan?.tier).toBe('free');
    expect(store.plans.plan?.billingMode).toBe('flat');
    expect(store.plans.plan?.licensedSeats).toBeNull();
    expect(store.plans.plan?.entitlements.maxMembers).toBe(3);

    const set = await store.plans.grant({
      alphaEarlyAdopter: true,
      overrides: { ...NO_OVERRIDES, maxMembers: 80 },
      reason: '  Alpha early adopter ',
    });
    expect(set?.tier).toBe('team');
    expect(set?.grantedBy).toBe(readerId);
    expect(set?.reason).toBe('Alpha early adopter');
    expect(set?.entitlements.maxMembers).toBe(80);
    expect(set?.entitlements.maxApiTokensPerMember).toBeNull();
    expect(store.plans.plan).toEqual(set);
    const recorded = world.operatorAuditLog.filter((each) => each.action === 'grant_entitlements');
    expect(recorded.map((each) => [each.targetOrgId, each.reason])).toEqual([
      [orgId, 'Alpha early adopter'],
    ]);

    const usage = await organizations.usage(orgId);
    expect(usage.tier).toBe('team');
    expect(usage.billingMode).toBe('flat');
    expect(usage.licensedSeats).toBeNull();
    expect(usage.enforced).toBe(false);
    // Off, as the server bounds nobody by a plan: only its own limits hold.
    expect(usage.entitlements.maxMembers).toBeNull();
    expect(usage.entitlements.maxStorageBytes).toBeNull();
    expect(usage.entitlements.formSubmissionsPerMonth).toBeNull();
    expect(usage.entitlements.canRequireSso).toBe(true);
    expect(usage.entitlements.maxFileBytes).toBe(LIMITS.fileBytes);
    expect(usage.period).toMatch(/^\d{4}-\d{2}$/);
    expect(usage.resetsAt).toBeGreaterThan(world.now());
  });

  it('refuses another tier for the alpha, a member count of none and no reason', async () => {
    const { api, orgId } = await setup();
    const refused = (request: Parameters<OperatorAdminApi['grantOrgEntitlements']>[1]) =>
      api.grantOrgEntitlements(orgId, request).then(
        () => undefined,
        (error: unknown) => error,
      );
    const alpha = await refused({
      tier: 'edu',
      alphaEarlyAdopter: true,
      overrides: NO_OVERRIDES,
      reason: 'both',
    });
    expect(alpha).toBeInstanceOf(BackendError);
    expect((alpha as BackendError).refusalAt('/alphaEarlyAdopter')).toBeDefined();
    const none = await refused({
      alphaEarlyAdopter: false,
      overrides: { ...NO_OVERRIDES, maxMembers: 0 },
      reason: 'none',
    });
    expect((none as BackendError).refusalAt('/overrides')).toBeDefined();
    const unexplained = await refused({
      alphaEarlyAdopter: false,
      overrides: NO_OVERRIDES,
      reason: ' ',
    });
    expect((unexplained as BackendError).status).toBe(400);
    await expect(api.orgEntitlements('not-an-organization')).rejects.toMatchObject({ status: 404 });
  });

  it('reads a request as the server does: members left out take their defaults', async () => {
    const { api, orgId } = await setup();
    const set = await api.grantOrgEntitlements(orgId, { tier: 'edu', reason: 'defaults' });
    expect(set.alphaEarlyAdopter).toBe(false);
    expect(set.overrides).toEqual(NO_OVERRIDES);
    const refused = (request: unknown, id = orgId) =>
      api.grantOrgEntitlements(id, request as EntitlementGrantRequest).then(
        () => undefined,
        (error: unknown) => (error as BackendError).status,
      );
    expect(await refused({ reason: 'gold', tier: 'gold' })).toBe(400);
    expect(await refused({ reason: 'extra', extra: true })).toBe(400);
    expect(await refused({ reason: 'extra', overrides: { maxSeats: 3 } })).toBe(400);
    expect(await refused({ reason: 'body first', tier: 'gold' }, 'not-an-organization')).toBe(400);
  });

  it('scales per-seat pools, auto-snaps at break-even, and rejects invalid billing selections', async () => {
    const { api, orgId } = await setup();
    const GiB = 1024 ** 3;
    const perSeat = await api.grantOrgEntitlements(orgId, {
      tier: 'team',
      billingMode: 'per_seat',
      licensedSeats: 3,
      reason: '3-seat pilot',
    });
    expect(perSeat.billingMode).toBe('per_seat');
    expect(perSeat.licensedSeats).toBe(3);
    expect(perSeat.entitlements.maxMembers).toBe(3);
    expect(perSeat.entitlements.maxStorageBytes).toBe(150 * GiB);
    expect(perSeat.entitlements.workspaceMailPerMonth).toBe(7_500);
    expect(perSeat.entitlements.formSubmissionsPerMonth).toBe(7_500);
    expect(perSeat.entitlements.canUseBoardAutomations).toBe(true);
    expect(perSeat.entitlements.canUseOrgWebhooks).toBe(true);

    // Auto-Snap Pricing Invariant: TEAM >= 5, EDU_PRO >= 7, TEAM_PRO >= 6 -> flat.
    const snappedTeam = await api.grantOrgEntitlements(orgId, {
      tier: 'team',
      billingMode: 'per_seat',
      licensedSeats: 5,
      reason: 'auto-snap team',
    });
    expect(snappedTeam.billingMode).toBe('flat');
    expect(snappedTeam.licensedSeats).toBeNull();
    expect(snappedTeam.entitlements.maxMembers).toBeNull();

    const snappedEduPro = await api.grantOrgEntitlements(orgId, {
      tier: 'edu_pro',
      billingMode: 'per_seat',
      licensedSeats: 7,
      reason: 'auto-snap edu_pro',
    });
    expect(snappedEduPro.billingMode).toBe('flat');
    expect(snappedEduPro.licensedSeats).toBeNull();

    const snappedTeamPro = await api.grantOrgEntitlements(orgId, {
      tier: 'team_pro',
      billingMode: 'per_seat',
      licensedSeats: 6,
      reason: 'auto-snap team_pro',
    });
    expect(snappedTeamPro.billingMode).toBe('flat');
    expect(snappedTeamPro.licensedSeats).toBeNull();
    expect(snappedTeamPro.entitlements.canRequireSso).toBe(true);

    await expect(
      api.grantOrgEntitlements(orgId, {
        tier: 'free',
        billingMode: 'per_seat',
        licensedSeats: 2,
        reason: 'free cannot be per_seat',
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      api.grantOrgEntitlements(orgId, {
        tier: 'team',
        billingMode: 'per_seat',
        licensedSeats: 0,
        reason: 'zero seats',
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      api.grantOrgEntitlements(orgId, {
        tier: 'team',
        billingMode: 'flat',
        licensedSeats: 3,
        reason: 'flat with seats',
      }),
    ).rejects.toMatchObject({ status: 400 });

    // Restating the same tier without billingMode preserves per_seat.
    await api.grantOrgEntitlements(orgId, {
      tier: 'team',
      billingMode: 'per_seat',
      licensedSeats: 3,
      reason: 'set per-seat',
    });
    const kept = await api.grantOrgEntitlements(orgId, {
      tier: 'team',
      overrides: { ...NO_OVERRIDES, trashRetentionDays: 120 },
      reason: 'keep per-seat',
    });
    expect(kept.billingMode).toBe('per_seat');
    expect(kept.licensedSeats).toBe(3);
  });

  it('clears stale stats and statsLoaded when switching statsDays so step-up retry works', async () => {
    const { api } = await setup();
    let failSeven = true;
    const wrapped: OperatorAdminApi = new Proxy(api, {
      get(target, key) {
        if (key === 'productStats') {
          return (days: number) => {
            if (days === 7 && failSeven) {
              return Promise.reject(
                new BackendError(403, { status: 403, reason: 'password_confirmation_required' }),
              );
            }
            return target.productStats(days);
          };
        }
        const value: unknown = Reflect.get(target, key, target);
        return typeof value === 'function' ? (value as () => unknown).bind(target) : value;
      },
    });
    const store = new OperatorAdminStore(wrapped);
    await store.load();
    await store.plans.loadStats(30);
    expect(store.plans.statsLoaded).toBe(true);
    expect(store.plans.stats).toBeDefined();

    await store.plans.loadStats(7);
    expect(store.plans.statsDays).toBe(7);
    expect(store.plans.statsLoaded).toBe(false);
    expect(store.plans.stats).toBeUndefined();
    expect(store.stepUpModal).toBe(true);

    failSeven = false;
    await store.plans.loadStats();
    expect(store.plans.statsLoaded).toBe(true);
    expect(store.plans.stats).toBeDefined();
  });

  it('drops the plan of an organization named before', async () => {
    const { api, orgId } = await setup();
    const first = deferred<OperatorOrgEntitlements>();
    const slow: OperatorAdminApi = new Proxy(api, {
      get(target, key) {
        if (key === 'orgEntitlements') {
          return (id: string) => (id === 'first' ? first.promise : target.orgEntitlements(id));
        }
        const value: unknown = Reflect.get(target, key, target);
        return typeof value === 'function' ? (value as () => unknown).bind(target) : value;
      },
    });
    const store = new OperatorAdminStore(slow);
    await store.load();
    const earlier = store.plans.load('first');
    await store.plans.load(orgId);
    const shown = store.plans.plan;
    if (!shown) throw new Error('the plan of the organization named last is shown');
    first.resolve({ ...shown, orgId: 'first' });
    await earlier;
    expect(store.plans.plan?.orgId).toBe(orgId);
    expect(store.plans.loading).toBe(false);

    store.plans.forget();
    expect(store.plans.plan).toBeUndefined();
    expect(
      await store.plans.grant({ alphaEarlyAdopter: false, overrides: NO_OVERRIDES, reason: 'x' }),
    ).toBeUndefined();
  });
});
