import { describe, expect, it } from 'vitest';

import { MAX_SEATS, parsePositiveSeats } from '$lib/logic/plan-billing.ts';
import { pageMemoryOrgMembers } from '$lib/state/memory/org-members.ts';
import {
  computeMemoryMeters,
  MEMORY_TIER_CATALOG,
  quoteMemoryPlan,
} from '$lib/state/memory/plan-catalog.ts';
import { grantPlan, grantRequestOf } from '$lib/state/memory/plans.ts';
import { World } from '$lib/state/memory/world.ts';
import type { OrgMember } from '$lib/state/organization.ts';
import type { Tier, TierEntitlements } from '$lib/state/plan-types.ts';

const GIB = 1024 ** 3;
const TIB = 1024 ** 4;

function rowOf(tier: Tier): TierEntitlements {
  const row = MEMORY_TIER_CATALOG.find((each) => each.tier === tier);
  if (!row) throw new Error(`missing tier ${tier}`);
  return row;
}

describe('parsePositiveSeats and memory plan quote simulator', () => {
  it('parses only positive whole integers within i32::MAX for seat counts', () => {
    expect(parsePositiveSeats('1')).toBe(1);
    expect(parsePositiveSeats(' 42 ')).toBe(42);
    expect(parsePositiveSeats(String(MAX_SEATS))).toBe(2_147_483_647);
    expect(parsePositiveSeats('2147483648')).toBeNull();
    expect(parsePositiveSeats('')).toBeNull();
    expect(parsePositiveSeats('   ')).toBeNull();
    expect(parsePositiveSeats('0')).toBeNull();
    expect(parsePositiveSeats('-3')).toBeNull();
    expect(parsePositiveSeats('2.5')).toBeNull();
    expect(parsePositiveSeats('3abc')).toBeNull();
    expect(parsePositiveSeats('999999999999999999999')).toBeNull();
    expect(() =>
      quoteMemoryPlan({ tier: 'team', billingMode: 'per_seat', seats: 2_147_483_648 }),
    ).toThrow(/positive integer/);
  });

  it('rejects per-seat quotes on flat-only tiers and alpha grants on ineligible tiers', () => {
    const world = new World();
    const org = { id: 'o1', name: 'Acme' };
    expect(MEMORY_TIER_CATALOG.some((row) => row.supportsPerSeat)).toBe(true);
    expect(MEMORY_TIER_CATALOG.some((row) => !row.supportsPerSeat)).toBe(true);
    expect(MEMORY_TIER_CATALOG.some((row) => row.allowsAlphaEarlyAdopter)).toBe(true);
    expect(MEMORY_TIER_CATALOG.some((row) => !row.allowsAlphaEarlyAdopter)).toBe(true);

    for (const row of MEMORY_TIER_CATALOG) {
      if (row.supportsPerSeat) {
        const quoted = quoteMemoryPlan({ tier: row.tier, billingMode: 'per_seat', seats: 1 });
        expect(quoted.billingMode).toBe('per_seat');
        expect(quoted.licensedSeats).toBe(1);
      } else {
        expect(() =>
          quoteMemoryPlan({ tier: row.tier, billingMode: 'per_seat', seats: 1 }),
        ).toThrow(/per-seat billing is not available/);
      }

      const grantReq = grantRequestOf({
        tier: row.tier,
        billingMode: 'flat',
        licensedSeats: null,
        alphaEarlyAdopter: true,
        reason: 'eligibility check',
      });
      if (row.allowsAlphaEarlyAdopter) {
        const granted = grantPlan(world, org, grantReq, 'u1');
        expect(granted.tier).toBe(row.tier);
        expect(granted.alphaEarlyAdopter).toBe(true);
      } else {
        expect(() => grantPlan(world, org, grantReq, 'u1')).toThrow(/alpha early adopter/);
      }
    }
  });

  it('auto-snaps EDU_PRO >= 7, TEAM >= 5, and TEAM_PRO >= 6 in memory simulator', () => {
    for (const [tier, maxPerSeat, breakEven] of [
      ['edu_pro', 6, 7],
      ['team', 4, 5],
      ['team_pro', 5, 6],
    ] as const) {
      for (let seats = 1; seats <= maxPerSeat; seats++) {
        const below = quoteMemoryPlan({ tier, billingMode: 'per_seat', seats });
        expect(below.billingMode).toBe('per_seat');
        expect(below.licensedSeats).toBe(seats);
        expect(below.snappedToFlat).toBe(false);
        expect(below.breakEvenSeats).toBe(breakEven);
      }
      for (const seats of [breakEven, breakEven + 1, 25]) {
        const snapped = quoteMemoryPlan({ tier, billingMode: 'per_seat', seats });
        expect(snapped.billingMode).toBe('flat');
        expect(snapped.licensedSeats).toBeNull();
        expect(snapped.snappedToFlat).toBe(true);
        expect(snapped.breakEvenSeats).toBe(breakEven);
      }
    }
  });

  it('scales resource pools linearly per seat while keeping boolean capabilities', () => {
    const eduPro1 = quoteMemoryPlan({ tier: 'edu_pro', billingMode: 'per_seat', seats: 1 });
    expect(eduPro1.entitlements.maxMembers).toBe(1);
    expect(eduPro1.entitlements.maxStorageBytes).toBe(40 * GIB);
    expect(eduPro1.entitlements.workspaceMailPerMonth).toBe(1_500);
    expect(eduPro1.entitlements.formSubmissionsPerMonth).toBe(1_500);
    expect(eduPro1.entitlements.canExportAuditLog).toBe(true);
    expect(eduPro1.entitlements.canSealRevisions).toBe(true);

    const teamProSnap = quoteMemoryPlan({ tier: 'team_pro', billingMode: 'per_seat', seats: 6 });
    expect(teamProSnap.snappedToFlat).toBe(true);
    expect(teamProSnap.entitlements.maxMembers).toBeNull();
    expect(teamProSnap.entitlements.maxStorageBytes).toBe(TIB);
  });

  it('computes forms meter with 10% form_grace (near inside grace, over at cap+grace)', () => {
    const free = rowOf('free').entitlements;
    const inGrace = computeMemoryMeters(free, {
      members: 1,
      storageBytes: 0,
      formSubmissions: 210,
      workspaceMail: 0,
    }).find((m) => m.capability === 'form_submissions_per_month');
    expect(inGrace).toEqual({
      capability: 'form_submissions_per_month',
      used: 210,
      limit: 200,
      percent: 100,
      state: 'near',
    });

    const atHardCap = computeMemoryMeters(free, {
      members: 1,
      storageBytes: 0,
      formSubmissions: 220,
      workspaceMail: 0,
    }).find((m) => m.capability === 'form_submissions_per_month');
    expect(atHardCap?.state).toBe('over');

    const nearFloor = computeMemoryMeters(free, {
      members: 1,
      storageBytes: 0,
      formSubmissions: 199,
      workspaceMail: 0,
    }).find((m) => m.capability === 'form_submissions_per_month');
    expect(nearFloor?.percent).toBe(99);
    expect(nearFloor?.state).toBe('near');
  });

  it('matches family-name-first searches and rejects invalid cursors in pageMemoryOrgMembers', () => {
    const members: OrgMember[] = [
      {
        userId: 'u1',
        username: 'yhkim',
        displayName: 'Younghwan',
        name: {
          firstName: '영환',
          lastName: '김',
          latinFirstName: 'Younghwan',
          latinLastName: 'Kim',
          customName: '',
          nameShown: 'name',
          title: null,
          credentials: [],
        },
        role: 'admin',
      },
    ];
    expect(pageMemoryOrgMembers(members, { q: '김 영환' }).members.map((m) => m.userId)).toEqual([
      'u1',
    ]);
    expect(
      pageMemoryOrgMembers(members, { q: 'Kim Younghwan' }).members.map((m) => m.userId),
    ).toEqual(['u1']);
    expect(() => pageMemoryOrgMembers(members, { cursor: 'not-a-cursor' })).toThrow(/cursor/);
  });
});
