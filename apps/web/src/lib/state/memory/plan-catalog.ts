/**
 * Seeded 6-tier catalog and in-memory server simulator for plan quotes and usage meters
 * (used only by the memory backend for local preview, Storybook, and tests).
 */
import { MAX_SEATS } from '../../logic/plan-billing.ts';
import type {
  BillingMode,
  Capability,
  EntitlementsView,
  MeterState,
  PlanQuote,
  PlanQuoteRequest,
  Tier,
  TierEntitlements,
  UsageMeter,
  UsageMeters,
} from '../plan-types.ts';

import { fail } from './refuse.ts';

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
  supportsPerSeat: false,
  allowsAlphaEarlyAdopter: false,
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
    supportsPerSeat: true,
    allowsAlphaEarlyAdopter: true,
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
    supportsPerSeat: true,
    allowsAlphaEarlyAdopter: true,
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
    supportsPerSeat: true,
    allowsAlphaEarlyAdopter: true,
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

export function tierRowOf(tier: Tier): TierEntitlements {
  const row = MEMORY_TIER_CATALOG.find((each) => each.tier === tier);
  if (!row) throw new Error(`missing memory tier row: ${tier}`);
  return row;
}

export function cloneCatalog(): TierEntitlements[] {
  return MEMORY_TIER_CATALOG.map((row) => ({ ...row, entitlements: { ...row.entitlements } }));
}

function scaledCap(seats: number, perSeat: number | null, flat: number | null): number | null {
  if (perSeat === null) return flat;
  const scaled = seats * perSeat;
  return flat === null ? scaled : Math.min(scaled, flat);
}

/** Simulates server `PlanQuote::resolve` in memory (Auto-Snap + per-seat pool math). */
export function quoteMemoryPlan(request: PlanQuoteRequest): PlanQuote {
  const row = tierRowOf(request.tier);
  const seats = request.seats ?? null;
  if (request.billingMode === 'flat') {
    if (seats !== null) {
      fail(400, 'seats cannot be set when billingMode is flat', { field: 'seats' });
    }
    return {
      billingMode: 'flat',
      licensedSeats: null,
      snappedToFlat: false,
      breakEvenSeats: row.perSeatBreakEvenSeats,
      entitlements: { ...row.entitlements },
    };
  }
  if (!row.supportsPerSeat || row.perSeatBreakEvenSeats === null) {
    fail(400, `per-seat billing is not available on ${request.tier}`, { field: 'billingMode' });
  }
  if (seats === null || !Number.isSafeInteger(seats) || seats < 1 || seats > MAX_SEATS) {
    fail(400, 'seats must be a positive integer', { field: 'seats' });
  }
  if (seats >= row.perSeatBreakEvenSeats) {
    return {
      billingMode: 'flat',
      licensedSeats: null,
      snappedToFlat: true,
      breakEvenSeats: row.perSeatBreakEvenSeats,
      entitlements: { ...row.entitlements },
    };
  }
  return {
    billingMode: 'per_seat',
    licensedSeats: seats,
    snappedToFlat: false,
    breakEvenSeats: row.perSeatBreakEvenSeats,
    entitlements: {
      ...row.entitlements,
      maxMembers: seats,
      maxStorageBytes: scaledCap(seats, row.perSeatStorageBytes, row.entitlements.maxStorageBytes),
      workspaceMailPerMonth: scaledCap(
        seats,
        row.perSeatMailPerMonth,
        row.entitlements.workspaceMailPerMonth,
      ),
      formSubmissionsPerMonth: scaledCap(
        seats,
        row.perSeatFormsPerMonth,
        row.entitlements.formSubmissionsPerMonth,
      ),
    },
  };
}

/** Normalizes a stored or granted billing selection against `row` in the memory backend. */
export function normalizeMemoryBilling(
  row: TierEntitlements,
  mode: BillingMode,
  seats: number | null,
): { billingMode: BillingMode; licensedSeats: number | null } {
  if (mode === 'flat' || !row.supportsPerSeat || row.perSeatBreakEvenSeats === null) {
    return { billingMode: 'flat', licensedSeats: null };
  }
  if (seats !== null && seats >= row.perSeatBreakEvenSeats) {
    return { billingMode: 'flat', licensedSeats: null };
  }
  return { billingMode: 'per_seat', licensedSeats: seats };
}

function computeMeter(
  capability: Capability,
  used: number,
  limit: number | null,
  grace: number,
): UsageMeter {
  if (limit === null) {
    return { capability, used, limit: null, percent: null, state: 'ok' };
  }
  if (limit === 0) {
    return { capability, used, limit: 0, percent: used > 0 ? 100 : 0, state: 'blocked' };
  }
  const percent = Math.min(100, Math.floor((used * 100) / limit));
  const hardCap = limit + grace;
  let state: MeterState = 'ok';
  if (used > hardCap) state = 'blocked';
  else if (used === hardCap) state = 'over';
  else if (used * 100 >= limit * 80) state = 'near';
  return { capability, used, limit, percent, state };
}

/** Simulates server `UsageMeter::for_usage` in memory (including `form_grace`). */
export function computeMemoryMeters(
  entitlements: EntitlementsView,
  usage: UsageMeters,
): UsageMeter[] {
  const formGrace =
    entitlements.formSubmissionsPerMonth === null
      ? 0
      : Math.floor(entitlements.formSubmissionsPerMonth / 10);
  return [
    computeMeter('max_members', usage.members, entitlements.maxMembers, 0),
    computeMeter('max_storage_bytes', usage.storageBytes, entitlements.maxStorageBytes, 0),
    computeMeter(
      'form_submissions_per_month',
      usage.formSubmissions,
      entitlements.formSubmissionsPerMonth,
      formGrace,
    ),
    computeMeter(
      'workspace_mail_per_month',
      usage.workspaceMail,
      entitlements.workspaceMailPerMonth,
      0,
    ),
  ];
}
