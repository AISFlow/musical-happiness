/**
 * The plans of the organizations, part of the data boundary (`backend.ts`): what an
 * organization's administrators read of its plan and of what it used
 * (`Organizations.usage`, `getOrgUsage`), and what an operator reads and sets of it
 * (`OperatorAdminApi.orgEntitlements`, `grantOrgEntitlements`). What a plan lets an
 * organization use is the server's to resolve: the app names a tier and shows the
 * numbers served by the API, and hard-codes no plan limits.
 */

/** A capability tier an organization is on. */
export type Tier = 'free' | 'edu' | 'edu_pro' | 'team' | 'team_pro' | 'enterprise';

/** Every tier, in the order an operator picks from. */
export const TIERS: readonly Tier[] = ['free', 'edu', 'edu_pro', 'team', 'team_pro', 'enterprise'];

/** Orthogonal billing axis for an organization's resource pools and seat cap. */
export type BillingMode = 'flat' | 'per_seat';

/** Every billing mode. */
export const BILLING_MODES: readonly BillingMode[] = ['flat', 'per_seat'];

/** What a plan grants: a number of something, retention days, or a boolean capability. */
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
  | 'trash_retention_days'
  | 'can_use_byok_embeddings'
  | 'can_use_hosted_embeddings'
  | 'can_enforce_private_embeddings'
  | 'can_use_hwp_rag'
  | 'can_edit_hwp_studio'
  | 'can_ingest_doi_arxiv'
  | 'can_use_fsrs'
  | 'can_seal_revisions'
  | 'can_use_board_automations'
  | 'can_use_org_webhooks'
  | 'can_manage_enterprise_policies';

/**
 * What an organization may use, resolved within the server's limits: a number, or
 * `null` for no limit / indefinite retention.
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
  trashRetentionDays: number | null;
  canUseByokEmbeddings: boolean;
  canUseHostedEmbeddings: boolean;
  canEnforcePrivateEmbeddings: boolean;
  canUseHwpRag: boolean;
  canEditHwpStudio: boolean;
  canIngestDoiArxiv: boolean;
  canUseFsrs: boolean;
  canSealRevisions: boolean;
  canUseBoardAutomations: boolean;
  canUseOrgWebhooks: boolean;
  canManageEnterprisePolicies: boolean;
}

/**
 * What an operator sets in place of a tier's values, each on its own: `null` keeps
 * the tier's.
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
  trashRetentionDays: number | null;
  canUseByokEmbeddings: boolean | null;
  canUseHostedEmbeddings: boolean | null;
  canEnforcePrivateEmbeddings: boolean | null;
  canUseHwpRag: boolean | null;
  canEditHwpStudio: boolean | null;
  canIngestDoiArxiv: boolean | null;
  canUseFsrs: boolean | null;
  canSealRevisions: boolean | null;
  canUseBoardAutomations: boolean | null;
  canUseOrgWebhooks: boolean | null;
  canManageEnterprisePolicies: boolean | null;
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
  trashRetentionDays: null,
  canUseByokEmbeddings: null,
  canUseHostedEmbeddings: null,
  canEnforcePrivateEmbeddings: null,
  canUseHwpRag: null,
  canEditHwpStudio: null,
  canIngestDoiArxiv: null,
  canUseFsrs: null,
  canSealRevisions: null,
  canUseBoardAutomations: null,
  canUseOrgWebhooks: null,
  canManageEnterprisePolicies: null,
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
  supportsPerSeat: boolean;
  allowsAlphaEarlyAdopter: boolean;
  perSeatBreakEvenSeats: number | null;
  perSeatStorageBytes: number | null;
  perSeatMailPerMonth: number | null;
  perSeatFormsPerMonth: number | null;
}

/** Request body for quoting a plan (`POST /org/{orgId}/plan-quote`, `POST /operator/plan-quote`). */
export interface PlanQuoteRequest {
  tier: Tier;
  billingMode: BillingMode;
  seats?: number | null | undefined;
}

/** Server-normalized billing mode and resolved pools for a requested plan. */
export interface PlanQuote {
  billingMode: BillingMode;
  licensedSeats: number | null;
  snappedToFlat: boolean;
  breakEvenSeats: number | null;
  entitlements: EntitlementsView;
}

/** Server-computed threshold state of one metered capability. */
export type MeterState = 'ok' | 'near' | 'over' | 'blocked';

/** One server-computed usage meter (accounting for `form_grace` on forms). */
export interface UsageMeter {
  capability: Capability;
  used: number;
  limit: number | null;
  percent: number | null;
  state: MeterState;
}

/** Server-computed EDU self-service verification status. */
export type EduStatus = 'none' | 'requestable' | 'pending' | 'verified';

/** An organization's plan and what it used, as its administrators read them. */
export interface OrgUsage {
  /** Whether the server bounds the organizations by their plans; off, nothing is refused. */
  enforced: boolean;
  tier: Tier;
  billingMode: BillingMode;
  licensedSeats: number | null;
  entitlements: EntitlementsView;
  usage: UsageMeters;
  /** Server-computed usage meters including `form_grace` for form submissions. */
  meters: UsageMeter[];
  /** The month (UTC) the monthly counts are of: `YYYY-MM`. */
  period: string;
  /** When the monthly counts start anew: the first instant of the next month (UTC). */
  resetsAt: number;
  /** Every tier's values and per-seat scaling within the server's ceilings, in display order. */
  tiers: TierEntitlements[];
  /** Whether this organization may start EDU self-service verification. */
  canRequestEdu: boolean;
  /** When EDU verification completed (epoch ms), or `null`/`undefined` if never verified. */
  eduVerifiedAt?: number | null | undefined;
  /** Server-computed EDU verification standing (`none` | `requestable` | `pending` | `verified`). */
  eduStatus: EduStatus;
}

/** Closed set of de-identified product statistics metrics (`product_daily_stats.metric`). */
export type ProductStatMetric =
  | 'orgs_by_tier'
  | 'storage_utilization'
  | 'forms_utilization'
  | 'mail_utilization'
  | 'active_orgs_forms'
  | 'active_orgs_mcp'
  | 'active_orgs_webdav'
  | 'edu_conversions';

/** Closed set of de-identified product statistics buckets (`product_daily_stats.bucket`). */
export type ProductStatBucket =
  | 'free'
  | 'edu'
  | 'edu_pro'
  | 'team'
  | 'team_pro'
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
  billingMode: BillingMode;
  licensedSeats: number | null;
  /** On a paid self-serve tier as an early adopter of the alpha. */
  alphaEarlyAdopter: boolean;
  overrides: EntitlementOverrides;
  /** Who set it last, if an operator did. */
  grantedBy: string | null;
  grantedAt: number;
  /** Why it was set last; empty for the plan an organization starts on. */
  reason: string;
  /** What it lets the organization use were the plans enforced. */
  entitlements: EntitlementsView;
  /** Full tier catalog from the server so `/admin` hard-codes no tier limits or thresholds. */
  tiers: TierEntitlements[];
}

/**
 * What an operator sets of an organization's plan: the tier (none keeps it), orthogonal
 * billing mode and licensed seats, alpha early adopter toggle, every override (one left
 * out is taken away), and why, which the server records.
 */
export interface EntitlementGrantRequest {
  tier?: Tier | null;
  billingMode?: BillingMode | null;
  licensedSeats?: number | null;
  /** Left out: false. */
  alphaEarlyAdopter?: boolean;
  /** Left out, each or all: none, which keeps the tier's value. */
  overrides?: Partial<EntitlementOverrides>;
  reason: string;
}

/** The secret modules of a shared organization, as the operator reads them. */
export interface OperatorSecretModules {
  orgId: string;
  name: string;
  /** Whether the accounting data module (and its studios) is on. */
  secretAccountingEnabled: boolean;
}

/** What the operator sets of an organization's secret modules, with a 1-500 character reason. */
export interface OperatorSecretModulesRequest {
  secretAccountingEnabled: boolean;
  reason: string;
}
