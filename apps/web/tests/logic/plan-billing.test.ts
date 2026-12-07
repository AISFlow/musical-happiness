import { describe, expect, it } from 'vitest';

import {
  allowsAlphaEarlyAdopter,
  normalizeBilling,
  resolveTierPool,
  supportsPerSeat,
} from '$lib/logic/plan-billing.ts';
import { MEMORY_TIER_CATALOG } from '$lib/state/memory/plans.ts';
import type { Tier, TierEntitlements } from '$lib/state/plan-types.ts';

const GIB = 1024 ** 3;
const TIB = 1024 ** 4;

function rowOf(tier: Tier): TierEntitlements {
  const row = MEMORY_TIER_CATALOG.find((each) => each.tier === tier);
  if (!row) throw new Error(`missing tier ${tier}`);
  return row;
}

describe('Auto-Snap Pricing Invariant & per-seat pool math', () => {
  it('marks only edu_pro, team, and team_pro as per-seat and alpha eligible', () => {
    expect(supportsPerSeat(rowOf('free'))).toBe(false);
    expect(supportsPerSeat(rowOf('edu'))).toBe(false);
    expect(supportsPerSeat(rowOf('edu_pro'))).toBe(true);
    expect(supportsPerSeat(rowOf('team'))).toBe(true);
    expect(supportsPerSeat(rowOf('team_pro'))).toBe(true);
    expect(supportsPerSeat(rowOf('enterprise'))).toBe(false);

    expect(allowsAlphaEarlyAdopter(rowOf('edu_pro'))).toBe(true);
    expect(allowsAlphaEarlyAdopter(rowOf('team'))).toBe(true);
    expect(allowsAlphaEarlyAdopter(rowOf('team_pro'))).toBe(true);
    expect(allowsAlphaEarlyAdopter(rowOf('free'))).toBe(false);
    expect(allowsAlphaEarlyAdopter(rowOf('enterprise'))).toBe(false);
  });

  it('auto-snaps EDU_PRO >= 7, TEAM >= 5, and TEAM_PRO >= 6 to flat-rate', () => {
    for (const [tier, maxPerSeat, breakEven] of [
      ['edu_pro', 6, 7],
      ['team', 4, 5],
      ['team_pro', 5, 6],
    ] as const) {
      const row = rowOf(tier);
      for (let seats = 1; seats <= maxPerSeat; seats++) {
        const below = normalizeBilling(row, 'per_seat', seats);
        expect(below).toEqual({
          billingMode: 'per_seat',
          licensedSeats: seats,
          snappedToFlat: false,
          breakEvenSeats: breakEven,
        });
      }
      for (const seats of [breakEven, breakEven + 1, 25]) {
        const snapped = normalizeBilling(row, 'per_seat', seats);
        expect(snapped).toEqual({
          billingMode: 'flat',
          licensedSeats: null,
          snappedToFlat: true,
          breakEvenSeats: breakEven,
        });
      }
    }
  });

  it('scales resource pools linearly per seat while keeping 100% of boolean capabilities at 1 seat', () => {
    const eduPro1 = resolveTierPool(rowOf('edu_pro'), 'per_seat', 1);
    expect(eduPro1.billing.billingMode).toBe('per_seat');
    expect(eduPro1.entitlements.maxMembers).toBe(1);
    expect(eduPro1.entitlements.maxStorageBytes).toBe(40 * GIB);
    expect(eduPro1.entitlements.workspaceMailPerMonth).toBe(1_500);
    expect(eduPro1.entitlements.formSubmissionsPerMonth).toBe(1_500);
    expect(eduPro1.entitlements.maxFileBytes).toBe(5 * GIB);
    expect(eduPro1.entitlements.trashRetentionDays).toBe(180);
    expect(eduPro1.entitlements.canExportAuditLog).toBe(true);
    expect(eduPro1.entitlements.canUseHostedEmbeddings).toBe(true);
    expect(eduPro1.entitlements.canSealRevisions).toBe(true);

    const team4 = resolveTierPool(rowOf('team'), 'per_seat', 4);
    expect(team4.entitlements.maxMembers).toBe(4);
    expect(team4.entitlements.maxStorageBytes).toBe(200 * GIB);
    expect(team4.entitlements.workspaceMailPerMonth).toBe(10_000);
    expect(team4.entitlements.canUseBoardAutomations).toBe(true);
    expect(team4.entitlements.canUseOrgWebhooks).toBe(true);

    const teamPro1 = resolveTierPool(rowOf('team_pro'), 'per_seat', 1);
    expect(teamPro1.entitlements.maxMembers).toBe(1);
    expect(teamPro1.entitlements.maxStorageBytes).toBe(120 * GIB);
    expect(teamPro1.entitlements.workspaceMailPerMonth).toBe(6_000);
    expect(teamPro1.entitlements.canRequireSso).toBe(true);
    expect(teamPro1.entitlements.canExportAuditLog).toBe(true);
    expect(teamPro1.entitlements.canUseBoardAutomations).toBe(true);
    expect(teamPro1.entitlements.canUseOrgWebhooks).toBe(true);

    const teamProSnap = resolveTierPool(rowOf('team_pro'), 'per_seat', 6);
    expect(teamProSnap.billing.billingMode).toBe('flat');
    expect(teamProSnap.billing.snappedToFlat).toBe(true);
    expect(teamProSnap.entitlements.maxMembers).toBeNull();
    expect(teamProSnap.entitlements.maxStorageBytes).toBe(TIB);
    expect(teamProSnap.entitlements.workspaceMailPerMonth).toBe(50_000);
  });
});
