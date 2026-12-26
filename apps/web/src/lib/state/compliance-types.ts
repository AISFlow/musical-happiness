/**
 * Korean PIPA compliance domain types: personal data disclosure packages,
 * re-consent requests, and SaaS operator compliance administration endpoints.
 */
import type { LegalPolicy, PolicyReading } from '../logic/legal-links.ts';
import type { PersonName } from '../logic/person-names.ts';

import type { ApiTokenScope } from './api-tokens.ts';
import type { OperatorOpencodeApproval, OperatorOpencodeApprovalRequest } from './assistant.ts';
import type {
  EntitlementGrantRequest,
  OperatorOrgEntitlements,
  OperatorProductStats,
  OperatorSecretModules,
  OperatorSecretModulesRequest,
  PlanQuote,
  PlanQuoteRequest,
} from './plan-types.ts';
import type { User } from './backend-model.ts';
import type { WorkspaceRole } from './people-types.ts';
import type { OrgRole } from './workspace-types.ts';

export type ConsentSource = 'signup' | 'invite_accept' | 'reconsent';
export type OperatorAuditChannel = 'web_admin' | 'unix_socket' | 'org_admin' | 'housekeeping';
export type OperatorAuditOutcome = 'succeeded' | 'refused' | 'failed';
export type AdminPrivilegeChannel = 'bootstrap' | 'web_admin' | 'unix_socket' | 'erasure';
export type PrivacyDestructionKind =
  | 'account_erased_grace'
  | 'account_erased_operator'
  | 'account_erased_self'
  | 'waitlist_erased'
  | 'expired_signup_purged'
  | 'org_purged_grace'
  | 'org_purged_operator';
export type PrivacyDestructionChannel =
  'housekeeping' | 'web_admin' | 'unix_socket' | 'self_service';
export type SignupValve = 'open' | 'edu_and_invite' | 'waitlist';
export type FeedbackCategory = 'bug' | 'feature' | 'usability' | 'other';

export interface SignupValveState {
  valve: SignupValve;
  updatedAt?: number | null | undefined;
}

export interface JoinWaitlistRequest {
  email: string;
  note?: string | undefined;
  language?: string | undefined;
  acceptedPrivacy: boolean;
}

export interface WaitlistEntry {
  id: string;
  email: string;
  note: string;
  language: string;
  pipaConsentedAt: number;
  createdAt: number;
}

export interface WaitlistPage {
  entries: WaitlistEntry[];
  total: number;
  nextBefore?: string | null | undefined;
}

export interface FeedbackSubmissionRequest {
  category: FeedbackCategory;
  summary: string;
  message: string;
  contactEmail?: string | undefined;
}

export interface FeedbackSubmitted {
  id: string;
  createdAt: number;
}

export interface FeedbackEntry {
  id: string;
  userId?: string | null | undefined;
  category: FeedbackCategory;
  summary: string;
  message: string;
  contactEmail: string;
  createdAt: number;
}

export interface FeedbackPage {
  entries: FeedbackEntry[];
  nextBefore?: string | null | undefined;
}

export interface ReconsentRequest {
  acceptedTerms: boolean;
  acceptedPrivacy: boolean;
  confirmedAge: boolean;
}

export interface ConsentRecord {
  id: string;
  termsVersion: string;
  privacyVersion: string;
  ageConfirmed: boolean;
  source: ConsentSource;
  createdAt: number;
}

export interface PersonalDataAccount extends PersonName {
  id: string;
  username: string;
  email: string;
  emailVerifiedAt?: number | null | undefined;
  displayName: string;
  isAdmin: boolean;
  createdAt: number;
  updatedAt: number;
  deletedAt?: number | null | undefined;
  deleteAfter?: number | null | undefined;
  termsVersion?: string | null | undefined;
  termsAcceptedAt?: number | null | undefined;
  privacyVersion?: string | null | undefined;
  privacyAcceptedAt?: number | null | undefined;
  ageConfirmedAt?: number | null | undefined;
  processingSuspendedAt?: number | null | undefined;
}

export interface PersonalDataIdentity {
  issuer: string;
  subject: string;
  email: string;
  createdAt: number;
}

export interface PersonalDataSession {
  id: string;
  userAgent: string;
  createdAt: number;
  lastUsedAt: number;
  expiresAt: number;
  loginOrgId?: string | null | undefined;
  loginIssuer?: string | null | undefined;
}

export interface PersonalDataApiToken {
  id: string;
  name: string;
  tokenPrefix: string;
  scope: ApiTokenScope;
  createdAt: number;
  lastUsedAt?: number | null | undefined;
  expiresAt: number;
  revokedAt?: number | null | undefined;
}

export interface PersonalDataOrganization {
  id: string;
  name: string;
  role: OrgRole;
  joinedAt: number;
}

export interface PersonalDataWorkspace {
  id: string;
  orgId: string;
  name: string;
  role: WorkspaceRole;
  joinedAt: number;
}

/**
 * One source of the account's personal data, `kind` saying which and so what it is
 * processed for: each kind has one purpose (PIPA Article 20).
 */
export type CollectionSource =
  | { kind: 'direct'; firstAt: number }
  | {
      kind: 'oidc';
      /** The provider's issuer; `null` for one whose identity is no longer tied. */
      issuer: string | null;
      organization: string | null;
      firstAt: number;
    }
  | {
      kind: 'invitation';
      /** The organization that invited, as it was named when the account was made. */
      organization: string | null;
      firstAt: number;
    };

/** The right to have the processing stopped (PIPA Article 37), and where to ask. */
export interface SuspensionRight {
  law: 'pipa_article_37';
  /** The privacy policy, as an absolute URL; `null` without one. */
  privacyUrl: string | null;
  suspendedAt: number | null;
}

/** Where the account's data came from, and how to have its processing stopped. */
export interface CollectionNotice {
  /** Oldest first. */
  sources: CollectionSource[];
  suspensionRight: SuspensionRight;
}

export interface PersonalDataPackage {
  exportedAt: number;
  account: PersonalDataAccount;
  identities: PersonalDataIdentity[];
  sessions: PersonalDataSession[];
  apiTokens: PersonalDataApiToken[];
  consents: ConsentRecord[];
  organizations: PersonalDataOrganization[];
  workspaces: PersonalDataWorkspace[];
  collectionNotice: CollectionNotice;
}

/** Data-subject rights capability exposed on both `Account` and `Backend.privacy`. */
export interface PersonalPrivacy {
  /** Exports the caller's PIPA Article 35 personal data package (`GET /users/me/personal-data`). */
  personalData(): Promise<PersonalDataPackage>;
  /**
   * Streams the caller's PIPA Article 35 portable ZIP archive (`GET /users/me/personal-data/export`),
   * or its part of the workspace `workspaceId` alone.
   */
  exportPersonalArchive?(workspaceId?: string): Promise<Blob>;
  /** Records explicit re-consent (`POST /users/me/consent`) and returns the updated `Me`. */
  reconsent(request: ReconsentRequest): Promise<User>;
  /** Active terms/privacy links and version tags (`getClientConfig`). */
  legalPolicy(reading?: PolicyReading): Promise<LegalPolicy>;
}

export interface PrivacyOfBackend {
  readonly privacy?: PersonalPrivacy | undefined;
}

export interface OperatorOverview {
  activeUserCount: number;
  suspendedUserCount: number;
  pendingDeletionUserCount: number;
  sharedOrganizationCount: number;
  uninspectedAuditCount: number;
  lastAuditInspectedAt?: number | null | undefined;
  termsVersion: string;
  privacyVersion: string;
  policyUpdatedAt?: number | null | undefined;
  signupValve?: SignupValve | undefined;
  waitlistCount?: number | undefined;
}

export interface OperatorPolicies {
  termsVersion: string;
  privacyVersion: string;
  policyUpdatedAt?: number | null | undefined;
  signupValve?: SignupValve | undefined;
  waitlistCount?: number | undefined;
}

export interface OperatorPoliciesRequest {
  termsVersion: string;
  privacyVersion: string;
  reason: string;
}

export interface OperatorUserOrganization {
  orgId: string;
  name: string;
  role: OrgRole;
}

export interface OperatorUserSummary {
  id: string;
  username: string;
  email: string;
  displayName: string;
  isAdmin: boolean;
  emailVerifiedAt?: number | null | undefined;
  createdAt: number;
  deletedAt?: number | null | undefined;
  deleteAfter?: number | null | undefined;
  processingSuspendedAt?: number | null | undefined;
  processingSuspendedReason?: string | null | undefined;
  termsVersion?: string | null | undefined;
  privacyVersion?: string | null | undefined;
  sharedOrganizations: OperatorUserOrganization[];
}

export interface OperatorUserSearchResponse {
  users: OperatorUserSummary[];
}

export interface OperatorSuspensionResult {
  userId: string;
  processingSuspendedAt?: number | null | undefined;
  processingSuspendedReason?: string | null | undefined;
}

export interface OperatorAuditEntry {
  id: string;
  actorUserId?: string | null | undefined;
  actorChannel: OperatorAuditChannel;
  clientIp: string;
  userAgent: string;
  action: string;
  subjectUserId?: string | null | undefined;
  targetOrgId?: string | null | undefined;
  reason: string;
  outcome: OperatorAuditOutcome;
  detail: unknown;
  createdAt: number;
  inspectedAt?: number | null | undefined;
  inspectedBy?: string | null | undefined;
}

export interface OperatorAuditPage {
  entries: OperatorAuditEntry[];
  nextBefore?: string | null | undefined;
}

export interface OperatorAuditInspectResult {
  inspectedCount: number;
  inspectedAt: number;
}

export interface AdminPrivilegeEntry {
  id: string;
  actorUserId?: string | null | undefined;
  actorChannel: AdminPrivilegeChannel;
  targetUserId: string;
  granted: boolean;
  reason: string;
  clientIp: string;
  createdAt: number;
}

export interface AdminPrivilegePage {
  entries: AdminPrivilegeEntry[];
  nextBefore?: string | null | undefined;
}

export interface PrivacyDestructionEntry {
  id: string;
  subjectRef: string;
  kind: PrivacyDestructionKind;
  actorChannel: PrivacyDestructionChannel;
  actorUserId?: string | null | undefined;
  reason: string;
  destroyedItems: unknown;
  createdAt: number;
}

export interface PrivacyDestructionPage {
  entries: PrivacyDestructionEntry[];
  nextBefore?: string | null | undefined;
}

/** Shared organization scheduled for deletion (`GET /api/v1/operator/organizations/pending-deletions`). */
export interface PendingOrgDeletion {
  orgId: string;
  name: string;
  requestedAt: number;
  purgeDueAt: number;
  requestedBy?: string | null | undefined;
}

export interface PendingOrgDeletionPage {
  entries: PendingOrgDeletion[];
  nextCursor: string | null;
}

export interface PendingOrgDeletionsQuery {
  limit?: number | undefined;
  cursor?: string | undefined;
}

/** Why an address is on the suppression list of outgoing mail. */
export type MailSuppressionReason =
  'hard_bounce' | 'complaint' | 'manual' | 'soft_bounce_threshold';

/** Who reported what put an address on the suppression list. */
export type MailEventSource = 'ses' | 'oci' | 'cloudflare' | 'relay' | 'operator';

/**
 * An address outgoing mail is not sent to, named by its keyed digest
 * (`hmac-sha256:<hex>`) and never by the address.
 */
export interface MailSuppression {
  id: string;
  addressRef: string;
  reason: MailSuppressionReason;
  source: MailEventSource;
  firstSeenAt: number;
  lastSeenAt: number;
  suppressedAt: number;
  eventCount: number;
}

export interface MailSuppressionPage {
  entries: MailSuppression[];
  nextBefore?: string | null | undefined;
}

/** What the list holds of one address: its suppression, and its bounces for a while. */
export interface MailSuppressionLookup {
  addressRef: string;
  suppression?: MailSuppression | null | undefined;
  softBounces: number;
}

export interface OperatorRegisterQuery {
  limit?: number | undefined;
  before?: string | undefined;
}

export interface OperatorAuditQuery extends OperatorRegisterQuery {
  uninspectedOnly?: boolean | undefined;
}

/** SaaS operator compliance API boundary (`/api/v1/operator/*`). */
export interface OperatorAdminApi {
  overview(): Promise<OperatorOverview>;
  updatePolicies(request: OperatorPoliciesRequest): Promise<OperatorPolicies>;
  searchUsers(query: string, reason: string): Promise<OperatorUserSearchResponse>;
  personalDataPackage(userId: string, reason: string): Promise<PersonalDataPackage>;
  setSuspension(
    userId: string,
    suspended: boolean,
    reason: string,
  ): Promise<OperatorSuspensionResult>;
  verifyEmail(userId: string, reason: string): Promise<void>;
  eraseUser(userId: string, reason: string): Promise<void>;
  releaseOrgSso(orgId: string, reason: string): Promise<void>;
  listAudit(query?: OperatorAuditQuery): Promise<OperatorAuditPage>;
  inspectAudit(upToId: string, note: string): Promise<OperatorAuditInspectResult>;
  listPrivileges(query?: OperatorRegisterQuery): Promise<AdminPrivilegePage>;
  listDestructions(query?: OperatorRegisterQuery): Promise<PrivacyDestructionPage>;
  listMailSuppressions(query?: OperatorRegisterQuery): Promise<MailSuppressionPage>;
  lookupMailSuppression(address: string, reason: string): Promise<MailSuppressionLookup>;
  suppressMailAddress(address: string, reason: string): Promise<MailSuppression>;
  liftMailSuppression(suppressionId: string, reason: string): Promise<MailSuppression>;
  /** The plan of a shared organization; 404 for an account's own space. */
  orgEntitlements(orgId: string): Promise<OperatorOrgEntitlements>;
  /** Sets the plan of a shared organization, recorded with the request's reason. */
  grantOrgEntitlements(
    orgId: string,
    request: EntitlementGrantRequest,
  ): Promise<OperatorOrgEntitlements>;
  /** Server-owned plan quote normalizing billing mode and resolved pools. */
  quotePlan?(request: PlanQuoteRequest): Promise<PlanQuote>;
  /** OpenCode written approval state of a shared organization; 404 for personal/system. */
  orgOpencodeApproval?(orgId: string): Promise<OperatorOpencodeApproval>;
  /** Records or updates an organization's written OpenCode approval with an audited reason. */
  setOrgOpencodeApproval?(
    orgId: string,
    request: OperatorOpencodeApprovalRequest,
  ): Promise<OperatorOpencodeApproval>;
  /** Withdraws an organization's written OpenCode approval, turning OpenCode off atomically. */
  withdrawOrgOpencodeApproval?(orgId: string, reason: string): Promise<OperatorOpencodeApproval>;
  /** The secret modules of a shared organization; 404 for an account's own space. */
  orgSecretModules(orgId: string): Promise<OperatorSecretModules>;
  /** Turns a secret module of a shared organization on or off, recorded with the reason. */
  setOrgSecretModules(
    orgId: string,
    request: OperatorSecretModulesRequest,
  ): Promise<OperatorSecretModules>;
  /** De-identified daily aggregate statistics for the last `days` UTC days (default 30). */
  productStats(days?: number): Promise<OperatorProductStats>;
  /** Updates the instance signup valve behind step-up + audit reason. */
  updateSignupValve?(valve: SignupValve, reason: string): Promise<SignupValveState>;
  /** Lists recorded waitlist entries newest-first. */
  listWaitlist?(query?: OperatorRegisterQuery): Promise<WaitlistPage>;
  /** Erases a waitlist entry and records PIPA destruction log. */
  eraseWaitlistEntry?(entryId: string, reason: string): Promise<void>;
  /** Lists stored native feedback submissions newest-first. */
  listFeedback?(query?: OperatorRegisterQuery): Promise<FeedbackPage>;
  /** Deletes a stored feedback submission behind step-up + audit reason. */
  deleteFeedbackEntry?(feedbackId: string, reason: string): Promise<void>;
  /** Lists shared organizations scheduled for deletion, ordered soonest to be purged first. */
  listPendingOrgDeletions?(query?: PendingOrgDeletionsQuery): Promise<PendingOrgDeletionPage>;
  /** Permanently purges a shared organization that is waiting to be deleted. */
  purgeOrganization?(orgId: string, reason: string): Promise<void>;
  /** Grants or revokes instance administrator privileges for a user account. */
  setUserAdmin?(userId: string, isAdmin: boolean): Promise<User>;
}
