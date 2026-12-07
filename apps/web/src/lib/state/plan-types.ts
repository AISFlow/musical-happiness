/**
 * The plans of the organizations, part of the data boundary (`backend.ts`): what an
 * organization's administrators read of its plan and of what it used
 * (`Organizations.usage`, `getOrgUsage`), and what an operator reads and sets of it
 * (`OperatorAdminApi.orgEntitlements`, `grantOrgEntitlements`). What a plan lets an
 * organization use is the server's to resolve: the app names a tier and shows the
 * numbers, and decides nothing by which tier it is.
 */

/** A plan an organization is on. */
export type Tier = 'free' | 'edu' | 'team' | 'enterprise';

/** Every tier, in the order an operator picks from. */
export const TIERS: readonly Tier[] = ['free', 'edu', 'team', 'enterprise'];

/** What a plan grants: a number of something, or a thing it lets an organization do. */
export type Capability =
  | 'max_members'
  | 'max_storage_bytes'
  | 'max_file_bytes'
  | 'form_submissions_per_month'
  | 'workspace_mail_per_month'
  | 'can_require_sso'
  | 'max_api_tokens_per_member'
  | 'max_org_webhooks'
  | 'can_hide_form_badge'
  | 'can_export_audit_log'
  | 'can_edit_hwp_studio';

/**
 * What an organization may use, resolved within the server's limits: a number, or
 * `null` for no limit but the server's.
 */
export interface EntitlementsView {
  maxMembers: number | null;
  maxStorageBytes: number | null;
  maxFileBytes: number | null;
  formSubmissionsPerMonth: number | null;
  workspaceMailPerMonth: number | null;
  canRequireSso: boolean;
  maxApiTokensPerMember: number | null;
  maxOrgWebhooks: number | null;
  canHideFormBadge: boolean;
  canExportAuditLog: boolean;
  canEditHwpStudio: boolean;
}

/**
 * What an operator sets in place of a tier's values, each on its own: `null` keeps
 * the tier's. An override is a number, never no limit.
 */
export interface EntitlementOverrides {
  maxMembers: number | null;
  maxStorageBytes: number | null;
  maxFileBytes: number | null;
  formSubmissionsPerMonth: number | null;
  workspaceMailPerMonth: number | null;
  canRequireSso: boolean | null;
  maxApiTokensPerMember: number | null;
  maxOrgWebhooks: number | null;
  canHideFormBadge: boolean | null;
  canExportAuditLog: boolean | null;
  canEditHwpStudio: boolean | null;
}

/** The overrides of none: every value the tier's. */
export const NO_OVERRIDES: EntitlementOverrides = {
  maxMembers: null,
  maxStorageBytes: null,
  maxFileBytes: null,
  formSubmissionsPerMonth: null,
  workspaceMailPerMonth: null,
  canRequireSso: null,
  maxApiTokensPerMember: null,
  maxOrgWebhooks: null,
  canHideFormBadge: null,
  canExportAuditLog: null,
  canEditHwpStudio: null,
};

/** What an organization used: now, and in the month its counts are of. */
export interface UsageMeters {
  members: number;
  storageBytes: number;
  formSubmissions: number;
  workspaceMail: number;
}

/** One tier row as the API returns it so the client hard-codes no plan numbers. */
export interface TierEntitlements {
  tier: Tier;
  entitlements: EntitlementsView;
}

/** An organization's plan and what it used, as its administrators read them. */
export interface OrgUsage {
  /** Whether the server bounds the organizations by their plans; off, nothing is refused. */
  enforced: boolean;
  tier: Tier;
  entitlements: EntitlementsView;
  usage: UsageMeters;
  /** The month (UTC) the monthly counts are of: `YYYY-MM`. */
  period: string;
  /** When the monthly counts start anew: the first instant of the next month (UTC). */
  resetsAt: number;
  /** Every tier's values within the server's ceilings, in display order. */
  tiers: TierEntitlements[];
  /** Whether this organization may start EDU self-service verification. */
  canRequestEdu: boolean;
  /** When EDU verification completed (epoch ms), or `null`/`undefined` if never verified. */
  eduVerifiedAt?: number | null | undefined;
}

/** Closed set of de-identified product statistics metrics (`product_daily_stats.metric`). */
export type ProductStatMetric =
  | 'orgs_by_tier'
  | 'storage_utilization'
  | 'forms_utilization'
  | 'mail_utilization'
  | 'active_orgs_forms'
  | 'active_orgs_mcp'
  | 'edu_conversions';

/** Closed set of de-identified product statistics buckets (`product_daily_stats.bucket`). */
export type ProductStatBucket =
  | 'free'
  | 'edu'
  | 'team'
  | 'enterprise'
  | '0_25'
  | '25_50'
  | '50_75'
  | '75_90'
  | '90_100'
  | 'over_100'
  | 'all';

/** One daily de-identified aggregate row (`count: null` when suppressed below `k = 5`). */
export interface ProductDailyStat {
  day: string;
  metric: ProductStatMetric;
  bucket: ProductStatBucket;
  count: number | null;
}

/** Operator view of trailing de-identified product statistics (`GET /api/v1/operator/stats`). */
export interface OperatorProductStats {
  days: number;
  suppressionThreshold: number;
  rows: ProductDailyStat[];
}

/** An organization's plan as its operator reads and sets it. */
export interface OperatorOrgEntitlements {
  orgId: string;
  name: string;
  tier: Tier;
  /** On TEAM as an early adopter of the alpha. */
  alphaEarlyAdopter: boolean;
  overrides: EntitlementOverrides;
  /** Who set it last, if an operator did. */
  grantedBy: string | null;
  grantedAt: number;
  /** Why it was set last; empty for the plan an organization starts on. */
  reason: string;
  /** What it lets the organization use were the plans enforced. */
  entitlements: EntitlementsView;
}

/**
 * What an operator sets of an organization's plan: the tier (none keeps it), the
 * alpha's toggle (TEAM, with no other tier), every override (one left out is taken
 * away), and why, which the server records.
 */
export interface EntitlementGrantRequest {
  tier?: Tier | null;
  /** Left out: false. */
  alphaEarlyAdopter?: boolean;
  /** Left out, each or all: none, which keeps the tier's value. */
  overrides?: Partial<EntitlementOverrides>;
  reason: string;
}
