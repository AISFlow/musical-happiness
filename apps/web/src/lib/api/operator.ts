/**
 * Server HTTP implementation of the `/api/v1/operator/*` SaaS operator
 * compliance boundary (`OperatorAdminApi`). Dynamically imported only when
 * an instance administrator enters `/admin`.
 */
import type {
  OperatorOpencodeApproval,
  OperatorOpencodeApprovalRequest,
} from '../state/assistant.ts';
import type { User } from '../state/backend-model.ts';
import type {
  AdminPrivilegePage,
  FeedbackPage,
  MailSuppression,
  MailSuppressionLookup,
  MailSuppressionPage,
  OperatorAdminApi,
  OperatorAuditInspectResult,
  OperatorAuditPage,
  OperatorAuditQuery,
  OperatorOverview,
  OperatorPolicies,
  OperatorPoliciesRequest,
  OperatorRegisterQuery,
  OperatorSuspensionResult,
  OperatorUserSearchResponse,
  PendingOrgDeletionPage,
  PendingOrgDeletionsQuery,
  PersonalDataPackage,
  PrivacyDestructionPage,
  SignupValve,
  SignupValveState,
  WaitlistPage,
} from '../state/compliance-types.ts';
import type {
  EntitlementGrantRequest,
  OperatorOrgEntitlements,
  OperatorProductStats,
  OperatorSecretModules,
  OperatorSecretModulesRequest,
} from '../state/plan-types.ts';

import { userOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';

export class ServerOperatorAdmin implements OperatorAdminApi {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  overview(): Promise<OperatorOverview> {
    return this.#http.request<Schemas['OperatorOverview']>('/api/v1/operator/overview');
  }

  updatePolicies(request: OperatorPoliciesRequest): Promise<OperatorPolicies> {
    const json: Schemas['OperatorPoliciesRequest'] = {
      termsVersion: request.termsVersion,
      privacyVersion: request.privacyVersion,
      reason: request.reason,
    };
    return this.#http.request<Schemas['OperatorPolicies']>(
      '/api/v1/operator/policies',
      {},
      { method: 'PUT', json },
    );
  }

  searchUsers(query: string, reason: string): Promise<OperatorUserSearchResponse> {
    const json: Schemas['OperatorUserSearchRequest'] = { query, reason };
    return this.#http.request<Schemas['OperatorUserSearchResponse']>(
      '/api/v1/operator/users/search',
      {},
      { method: 'POST', json },
    );
  }

  personalDataPackage(userId: string, reason: string): Promise<PersonalDataPackage> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    return this.#http.request<Schemas['PersonalDataPackage']>(
      '/api/v1/operator/users/{userId}/personal-data-package',
      { userId },
      { method: 'POST', json },
    );
  }

  setSuspension(
    userId: string,
    suspended: boolean,
    reason: string,
  ): Promise<OperatorSuspensionResult> {
    const json: Schemas['OperatorSuspensionRequest'] = { suspended, reason };
    return this.#http.request<Schemas['OperatorSuspensionResult']>(
      '/api/v1/operator/users/{userId}/suspension',
      { userId },
      { method: 'POST', json },
    );
  }

  async verifyEmail(userId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/users/{userId}/verify-email',
      { userId },
      { method: 'POST', json },
    );
  }

  async eraseUser(userId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/users/{userId}/erase',
      { userId },
      { method: 'POST', json },
    );
  }

  orgEntitlements(orgId: string): Promise<OperatorOrgEntitlements> {
    return this.#http.request<Schemas['OperatorOrgEntitlements']>(
      '/api/v1/operator/orgs/{orgId}/entitlements',
      { orgId },
    );
  }

  grantOrgEntitlements(
    orgId: string,
    request: EntitlementGrantRequest,
  ): Promise<OperatorOrgEntitlements> {
    const json: Schemas['EntitlementGrantRequest'] = request;
    return this.#http.request<Schemas['OperatorOrgEntitlements']>(
      '/api/v1/operator/orgs/{orgId}/entitlements',
      { orgId },
      { method: 'PUT', json },
    );
  }

  orgOpencodeApproval(orgId: string): Promise<OperatorOpencodeApproval> {
    return this.#http.request<Schemas['OperatorOpencodeApproval']>(
      '/api/v1/operator/orgs/{orgId}/opencode-approval',
      { orgId },
    );
  }

  setOrgOpencodeApproval(
    orgId: string,
    request: OperatorOpencodeApprovalRequest,
  ): Promise<OperatorOpencodeApproval> {
    const json: Schemas['OperatorOpencodeApprovalRequest'] = request;
    return this.#http.request<Schemas['OperatorOpencodeApproval']>(
      '/api/v1/operator/orgs/{orgId}/opencode-approval',
      { orgId },
      { method: 'PUT', json },
    );
  }

  withdrawOrgOpencodeApproval(orgId: string, reason: string): Promise<OperatorOpencodeApproval> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    return this.#http.request<Schemas['OperatorOpencodeApproval']>(
      '/api/v1/operator/orgs/{orgId}/opencode-approval',
      { orgId },
      { method: 'DELETE', json },
    );
  }

  orgSecretModules(orgId: string): Promise<OperatorSecretModules> {
    return this.#http.request<Schemas['OperatorSecretModules']>(
      '/api/v1/operator/orgs/{orgId}/secret-modules',
      { orgId },
    );
  }

  setOrgSecretModules(
    orgId: string,
    request: OperatorSecretModulesRequest,
  ): Promise<OperatorSecretModules> {
    const json: Schemas['OperatorSecretModulesRequest'] = request;
    return this.#http.request<Schemas['OperatorSecretModules']>(
      '/api/v1/operator/orgs/{orgId}/secret-modules',
      { orgId },
      { method: 'PUT', json },
    );
  }

  productStats(days = 30): Promise<OperatorProductStats> {
    return this.#http.request<Schemas['OperatorProductStats']>(
      '/api/v1/operator/stats',
      {},
      { query: { days } },
    );
  }

  async releaseOrgSso(orgId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/orgs/{orgId}/release-sso',
      { orgId },
      { method: 'POST', json },
    );
  }

  listAudit(query: OperatorAuditQuery = {}): Promise<OperatorAuditPage> {
    return this.#http.request<Schemas['OperatorAuditPage']>(
      '/api/v1/operator/registers/audit',
      {},
      {
        query: {
          limit: query.limit,
          before: query.before,
          uninspectedOnly: query.uninspectedOnly ? 'true' : undefined,
        },
      },
    );
  }

  inspectAudit(upToId: string, note: string): Promise<OperatorAuditInspectResult> {
    const json: Schemas['OperatorAuditInspectRequest'] = { upToId, note };
    return this.#http.request<Schemas['OperatorAuditInspectResult']>(
      '/api/v1/operator/registers/audit/inspect',
      {},
      { method: 'POST', json },
    );
  }

  listPrivileges(query: OperatorRegisterQuery = {}): Promise<AdminPrivilegePage> {
    return this.#http.request<Schemas['AdminPrivilegePage']>(
      '/api/v1/operator/registers/privileges',
      {},
      { query: { limit: query.limit, before: query.before } },
    );
  }

  listDestructions(query: OperatorRegisterQuery = {}): Promise<PrivacyDestructionPage> {
    return this.#http.request<Schemas['PrivacyDestructionPage']>(
      '/api/v1/operator/registers/destructions',
      {},
      { query: { limit: query.limit, before: query.before } },
    );
  }

  listMailSuppressions(query: OperatorRegisterQuery = {}): Promise<MailSuppressionPage> {
    return this.#http.request<Schemas['MailSuppressionPage']>(
      '/api/v1/operator/mail-suppressions',
      {},
      { query: { limit: query.limit, before: query.before } },
    );
  }

  lookupMailSuppression(address: string, reason: string): Promise<MailSuppressionLookup> {
    const json: Schemas['MailSuppressionAddressRequest'] = { address, reason };
    return this.#http.request<Schemas['MailSuppressionLookup']>(
      '/api/v1/operator/mail-suppressions/lookup',
      {},
      { method: 'POST', json },
    );
  }

  suppressMailAddress(address: string, reason: string): Promise<MailSuppression> {
    const json: Schemas['MailSuppressionAddressRequest'] = { address, reason };
    return this.#http.request<Schemas['MailSuppression']>(
      '/api/v1/operator/mail-suppressions',
      {},
      { method: 'POST', json },
    );
  }

  liftMailSuppression(suppressionId: string, reason: string): Promise<MailSuppression> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    return this.#http.request<Schemas['MailSuppression']>(
      '/api/v1/operator/mail-suppressions/{suppressionId}/lift',
      { suppressionId },
      { method: 'POST', json },
    );
  }

  updateSignupValve(valve: SignupValve, reason: string): Promise<SignupValveState> {
    const json: Schemas['UpdateSignupValveRequest'] = { valve, reason };
    return this.#http.request<Schemas['SignupValveState']>(
      '/api/v1/operator/signup-valve',
      {},
      { method: 'PUT', json },
    );
  }

  listWaitlist(query: OperatorRegisterQuery = {}): Promise<WaitlistPage> {
    return this.#http.request<Schemas['WaitlistPage']>(
      '/api/v1/operator/waitlist',
      {},
      { query: { limit: query.limit, before: query.before } },
    );
  }

  async eraseWaitlistEntry(entryId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/waitlist/{waitlistEntryId}',
      { waitlistEntryId: entryId },
      { method: 'DELETE', json },
    );
  }

  listFeedback(query: OperatorRegisterQuery = {}): Promise<FeedbackPage> {
    return this.#http.request<Schemas['FeedbackPage']>(
      '/api/v1/operator/feedback',
      {},
      { query: { limit: query.limit, before: query.before } },
    );
  }

  async deleteFeedbackEntry(feedbackId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/feedback/{feedbackId}',
      { feedbackId },
      { method: 'DELETE', json },
    );
  }

  listPendingOrgDeletions(query: PendingOrgDeletionsQuery = {}): Promise<PendingOrgDeletionPage> {
    return this.#http.request<Schemas['PendingOrgDeletionPage']>(
      '/api/v1/operator/organizations/pending-deletions',
      {},
      { query: { limit: query.limit, cursor: query.cursor } },
    );
  }

  async purgeOrganization(orgId: string, reason: string): Promise<void> {
    const json: Schemas['OperatorReasonRequest'] = { reason };
    await this.#http.request(
      '/api/v1/operator/organizations/{orgId}/purge',
      { orgId },
      { method: 'POST', json },
    );
  }

  async setUserAdmin(userId: string, isAdmin: boolean): Promise<User> {
    const json: Schemas['AdminChange'] = { isAdmin };
    const updated = await this.#http.request<Schemas['User']>(
      '/api/v1/users/{userId}/admin',
      { userId },
      { method: 'PUT', json },
    );
    return userOf(updated);
  }
}
