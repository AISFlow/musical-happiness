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
  canEditHwpStudio: null,
};

/** What an organization used: now, and in the month its counts are of. */
export interface UsageMeters {
  members: number;
  storageBytes: number;
  formSubmissions: number;
  workspaceMail: number;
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
