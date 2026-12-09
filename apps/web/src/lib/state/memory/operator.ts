/**
 * In-memory SaaS operator compliance implementation (`/api/v1/operator/*`).
 * Mirrors server step-up auth (`password_confirmation_required`), mandatory
 * reasons, immutable audit/privilege/destruction logs, and cursor pagination.
 */
import { isGone } from '../../logic/users.ts';
import type {
  AdminPrivilegePage,
  FeedbackPage,
  MailSuppression,
  MailSuppressionLookup,
  MailSuppressionPage,
  OperatorAdminApi,
  OperatorAuditEntry,
  OperatorAuditInspectResult,
  OperatorAuditPage,
  OperatorAuditQuery,
  OperatorOverview,
  OperatorPolicies,
  OperatorPoliciesRequest,
  OperatorRegisterQuery,
  OperatorSuspensionResult,
  OperatorUserSearchResponse,
  OperatorUserSummary,
  PersonalDataPackage,
  PrivacyDestructionPage,
  SignupValve,
  SignupValveState,
  User,
  WaitlistPage,
} from '../backend.ts';
import { BackendError } from '../backend.ts';
import type {
  EntitlementGrantRequest,
  OperatorOrgEntitlements,
  OperatorProductStats,
  OperatorSecretModules,
  OperatorSecretModulesRequest,
} from '../plan-types.ts';
import {
  liftSuppression,
  lookUpSuppression,
  suppressByHand,
  suppressionPage,
} from './operator-mail.ts';
import {
  checkTextField,
  digestRef,
  eraseMemoryWaitlistEntry,
  paginateByCursor,
  REASON_MAX_CHARS,
  recordMemoryAudit,
  type MemoryAuditOptions,
} from './operator-shared.ts';
import { secretModulesOf, switchSecretModules } from './secret-modules.ts';
import { buildPersonalDataPackage, sharedOrgsOf } from './privacy.ts';
import { grantPlan, grantRequestOf, operatorPlan, productStatsOf, sharedOrgOf } from './plans.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import { eraseUser as eraseMemoryUser } from './users.ts';
import type { World } from './world.ts';

export { ensureSeedComplianceLogs } from './operator-shared.ts';

const STEP_UP_WINDOW_MS = 15 * 60 * 1000;
const POLICY_MAX_CHARS = 64;
const QUERY_MAX_CHARS = 254;

export class MemoryOperatorAdmin implements OperatorAdminApi {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  #requireStepUp(): User {
    const user = this.#world.users.get(this.#userId);
    if (!user || isGone(user)) fail(401, 'no session');
    if (user.processingSuspendedAt !== undefined) {
      throw new BackendError(403, {
        reason: 'processing_suspended',
        detail: 'processing is suspended for this account',
      });
    }
    if (user.isAdmin !== true) {
      throw new BackendError(403, {
        reason: 'admin_required',
        detail: 'only an administrator of the instance may do this',
      });
    }
    const confirmedAt = this.#world.passwordConfirmedAt.get(this.#userId);
    if (confirmedAt === undefined || this.#world.now() - confirmedAt > STEP_UP_WINDOW_MS) {
      throw new BackendError(403, {
        reason: 'password_confirmation_required',
        detail: 'recent password confirmation is required for operator endpoints',
      });
    }
    return user;
  }

  #recordAudit(
    action: string,
    reason: string,
    options: MemoryAuditOptions = {},
  ): OperatorAuditEntry {
    return recordMemoryAudit(this.#world, this.#userId, action, reason, options);
  }

  #summaryOf(user: User): OperatorUserSummary {
    return {
      id: user.id,
      username: user.username,
      email: user.email,
      displayName: user.displayName,
      isAdmin: user.isAdmin === true,
      emailVerifiedAt: this.#world.userEmailVerifiedAt.get(user.id) ?? null,
      createdAt: user.createdAt,
      deletedAt: user.deletedAt ?? null,
      deleteAfter: this.#world.userDeleteAfter.get(user.id) ?? null,
      processingSuspendedAt: user.processingSuspendedAt ?? null,
      processingSuspendedReason: this.#world.userSuspensionReason.get(user.id) ?? null,
      termsVersion: user.termsVersion ?? null,
      privacyVersion: user.privacyVersion ?? null,
      sharedOrganizations: sharedOrgsOf(this.#world, user.id).map((org) => ({
        orgId: org.id,
        name: org.name,
        role: org.role,
      })),
    };
  }

  async overview(): Promise<OperatorOverview> {
    this.#requireStepUp();
    const liveUsers = [...this.#world.users.values()].filter((user) => !isGone(user));
    const activeUserCount = liveUsers.filter((user) => user.deletedAt === undefined).length;
    const suspendedUserCount = liveUsers.filter(
      (user) => user.deletedAt === undefined && user.processingSuspendedAt !== undefined,
    ).length;
    const pendingDeletionUserCount = liveUsers.filter(
      (user) => user.deletedAt !== undefined,
    ).length;
    const sharedOrgIds = new Set<string>();
    for (const user of liveUsers) {
      for (const org of sharedOrgsOf(this.#world, user.id)) sharedOrgIds.add(org.id);
    }
    const uninspectedAuditCount = this.#world.operatorAuditLog.filter(
      (entry) => entry.inspectedAt === null || entry.inspectedAt === undefined,
    ).length;
    const inspectedTimes = this.#world.operatorAuditLog
      .map((entry) => entry.inspectedAt)
      .filter((t): t is number => typeof t === 'number');
    const lastAuditInspectedAt = inspectedTimes.length > 0 ? Math.max(...inspectedTimes) : null;
    const { termsVersion, privacyVersion, policyUpdatedAt = null } = this.#world.policies;
    return Promise.resolve({
      activeUserCount,
      suspendedUserCount,
      pendingDeletionUserCount,
      sharedOrganizationCount: sharedOrgIds.size,
      uninspectedAuditCount,
      lastAuditInspectedAt,
      termsVersion,
      privacyVersion,
      policyUpdatedAt,
      signupValve: this.#world.signupValve.valve,
      waitlistCount: this.#world.signupWaitlist.length,
    });
  }

  async updatePolicies(request: OperatorPoliciesRequest): Promise<OperatorPolicies> {
    this.#requireStepUp();
    const reason = checkTextField('reason', request.reason, REASON_MAX_CHARS, true);
    const terms = checkTextField('termsVersion', request.termsVersion, POLICY_MAX_CHARS, false);
    const privacy = checkTextField(
      'privacyVersion',
      request.privacyVersion,
      POLICY_MAX_CHARS,
      false,
    );
    const now = this.#world.now();
    this.#world.policies = { termsVersion: terms, privacyVersion: privacy, policyUpdatedAt: now };
    this.#recordAudit('update_policies', reason, {
      detail: { termsVersion: terms, privacyVersion: privacy },
    });
    return Promise.resolve(copy(this.#world.policies));
  }

  async searchUsers(query: string, reason: string): Promise<OperatorUserSearchResponse> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const needle = checkTextField('query', query, QUERY_MAX_CHARS, true).toLowerCase();
    const matches = [...this.#world.users.values()]
      .filter(
        (user) =>
          !isGone(user) &&
          (user.id.toLowerCase().includes(needle) ||
            user.username.toLowerCase().includes(needle) ||
            user.email.toLowerCase().includes(needle) ||
            user.displayName.toLowerCase().includes(needle)),
      )
      .slice(0, 50)
      .map((user) => this.#summaryOf(user));
    this.#recordAudit('search_users', validReason, { detail: { resultCount: matches.length } });
    return Promise.resolve({ users: copy(matches) });
  }

  async personalDataPackage(userId: string, reason: string): Promise<PersonalDataPackage> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const pkg = buildPersonalDataPackage(this.#world, userId);
    this.#recordAudit('export_personal_data_package', validReason, { subjectUserId: userId });
    return Promise.resolve(copy(pkg));
  }

  #otherActiveAdminCount(excludeUserId: string): number {
    return [...this.#world.users.values()].filter(
      (u) =>
        u.id !== excludeUserId &&
        !isGone(u) &&
        u.deletedAt === undefined &&
        u.processingSuspendedAt === undefined &&
        u.isAdmin === true,
    ).length;
  }

  #checkErasable(userId: string): User {
    const target = this.#world.users.get(userId);
    if (!target || isGone(target)) fail(404, 'no such user');
    if (target.isAdmin === true && this.#otherActiveAdminCount(userId) === 0) {
      throw new BackendError(409, {
        reason: 'last_admin',
        detail: 'cannot erase the last active instance administrator',
      });
    }
    return target;
  }

  async setSuspension(
    userId: string,
    suspended: boolean,
    reason: string,
  ): Promise<OperatorSuspensionResult> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const target = this.#world.users.get(userId);
    if (!target || isGone(target)) fail(404, 'no such user');
    if (suspended && target.isAdmin === true && this.#otherActiveAdminCount(userId) === 0) {
      throw new BackendError(409, {
        reason: 'last_admin',
        detail: 'the instance must keep an active administrator',
      });
    }
    if (suspended) {
      const now = this.#world.now();
      target.processingSuspendedAt = now;
      this.#world.userSuspensionReason.set(userId, validReason);
    } else {
      target.processingSuspendedAt = undefined;
      this.#world.userSuspensionReason.delete(userId);
    }
    this.#recordAudit(
      suspended ? 'suspend_user_processing' : 'resume_user_processing',
      validReason,
      {
        subjectUserId: userId,
      },
    );
    return Promise.resolve({
      userId,
      processingSuspendedAt: target.processingSuspendedAt ?? null,
      processingSuspendedReason: this.#world.userSuspensionReason.get(userId) ?? null,
    });
  }

  async verifyEmail(userId: string, reason: string): Promise<void> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const target = this.#world.users.get(userId);
    if (!target || isGone(target)) fail(404, 'no such user');
    this.#world.userEmailVerifiedAt.set(userId, this.#world.now());
    this.#recordAudit('verify_user_email', validReason, { subjectUserId: userId });
    return Promise.resolve();
  }

  async eraseUser(userId: string, reason: string): Promise<void> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    this.#checkErasable(userId);
    const subjectRef = await digestRef(userId);
    const target = this.#checkErasable(userId);
    const wasAdmin = target.isAdmin === true;
    const now = this.#world.now();
    eraseMemoryUser(this.#world, userId);
    this.#world.userEmailVerifiedAt.delete(userId);
    this.#world.userSuspensionReason.delete(userId);
    this.#world.userDeleteAfter.delete(userId);
    if (wasAdmin) {
      this.#world.adminPrivilegeLog.push({
        id: this.#world.newId(),
        actorUserId: this.#userId,
        actorChannel: 'erasure',
        targetUserId: userId,
        granted: false,
        reason: validReason,
        clientIp: '127.0.0.1',
        createdAt: now,
      });
    }
    this.#world.privacyDestructionLog.push({
      id: this.#world.newId(),
      subjectRef,
      kind: 'account_erased_operator',
      actorChannel: 'web_admin',
      actorUserId: this.#userId,
      reason: validReason,
      destroyedItems: { account: 1, sessions: 1, personalSpace: 1 },
      createdAt: now,
    });
    this.#recordAudit('erase_user', validReason, {
      subjectUserId: userId,
      detail: { subjectRef },
    });
  }

  async releaseOrgSso(orgId: string, reason: string): Promise<void> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const org = sharedOrgOf(this.#world, orgId);
    this.#world.orgSsoRequired.set(org.id, false);
    this.#recordAudit('release_org_sso', validReason, { targetOrgId: org.id });
    return Promise.resolve();
  }

  async orgEntitlements(orgId: string): Promise<OperatorOrgEntitlements> {
    this.#requireStepUp();
    const org = sharedOrgOf(this.#world, orgId);
    return Promise.resolve(operatorPlan(this.#world, org.id, org.name));
  }

  async grantOrgEntitlements(
    orgId: string,
    request: EntitlementGrantRequest,
  ): Promise<OperatorOrgEntitlements> {
    this.#requireStepUp();
    const reason = checkTextField('reason', request.reason, REASON_MAX_CHARS, true);
    // The body is read before the organization is looked for, as the server reads it.
    const read = grantRequestOf({ ...request, reason });
    const org = sharedOrgOf(this.#world, orgId);
    const set = grantPlan(this.#world, org, read, this.#userId);
    const detail = { tier: set.tier, alphaEarlyAdopter: set.alphaEarlyAdopter };
    this.#recordAudit('grant_entitlements', reason, { targetOrgId: org.id, detail });
    return Promise.resolve(set);
  }

  async orgSecretModules(orgId: string): Promise<OperatorSecretModules> {
    this.#requireStepUp();
    return Promise.resolve(secretModulesOf(this.#world, sharedOrgOf(this.#world, orgId)));
  }

  async setOrgSecretModules(
    orgId: string,
    request: OperatorSecretModulesRequest,
  ): Promise<OperatorSecretModules> {
    this.#requireStepUp();
    const reason = checkTextField('reason', request.reason, REASON_MAX_CHARS, true);
    const org = sharedOrgOf(this.#world, orgId);
    const detail = switchSecretModules(this.#world, org.id, request.secretAccountingEnabled);
    this.#recordAudit('set_secret_modules', reason, { targetOrgId: org.id, detail });
    return Promise.resolve(secretModulesOf(this.#world, org));
  }

  async productStats(days = 30): Promise<OperatorProductStats> {
    this.#requireStepUp();
    return Promise.resolve(productStatsOf(this.#world, days));
  }

  async listAudit(query: OperatorAuditQuery = {}): Promise<OperatorAuditPage> {
    this.#requireStepUp();
    const source = query.uninspectedOnly
      ? this.#world.operatorAuditLog.filter(
          (entry) => entry.inspectedAt === null || entry.inspectedAt === undefined,
        )
      : this.#world.operatorAuditLog;
    return Promise.resolve(paginateByCursor(source, query));
  }

  async inspectAudit(upToId: string, note: string): Promise<OperatorAuditInspectResult> {
    this.#requireStepUp();
    const trimmedId = upToId.trim();
    const cursor = this.#world.operatorAuditLog.find((entry) => entry.id === trimmedId);
    if (!cursor) fail(404, 'operator audit entry not found');
    const validNote = checkTextField('note', note, REASON_MAX_CHARS, false);
    const now = this.#world.now();
    let inspectedCount = 0;
    for (const entry of this.#world.operatorAuditLog) {
      const eligible =
        (entry.inspectedAt === null || entry.inspectedAt === undefined) &&
        (entry.createdAt < cursor.createdAt ||
          (entry.createdAt === cursor.createdAt && entry.id <= cursor.id));
      if (eligible) {
        entry.inspectedAt = now;
        entry.inspectedBy = this.#userId;
        inspectedCount += 1;
      }
    }
    this.#recordAudit(
      'inspect_audit_log',
      validNote || 'monthly operator audit log inspection sign-off',
      { detail: { upToId: trimmedId, inspectedCount } },
    );
    return Promise.resolve({ inspectedCount, inspectedAt: now });
  }

  async listPrivileges(query: OperatorRegisterQuery = {}): Promise<AdminPrivilegePage> {
    this.#requireStepUp();
    const page = paginateByCursor(this.#world.adminPrivilegeLog, query);
    this.#recordAudit('list_privilege_register', 'list admin privilege register', {
      detail: { entryCount: page.entries.length },
    });
    return Promise.resolve(page);
  }

  async listDestructions(query: OperatorRegisterQuery = {}): Promise<PrivacyDestructionPage> {
    this.#requireStepUp();
    return Promise.resolve(paginateByCursor(this.#world.privacyDestructionLog, query));
  }

  async listMailSuppressions(query: OperatorRegisterQuery = {}): Promise<MailSuppressionPage> {
    this.#requireStepUp();
    const page = suppressionPage(this.#world, query);
    this.#recordAudit('list_mail_suppressions', 'list the suppression list of outgoing mail', {
      detail: { entryCount: page.entries.length },
    });
    return Promise.resolve(page);
  }

  async lookupMailSuppression(address: string, reason: string): Promise<MailSuppressionLookup> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const found = await lookUpSuppression(this.#world, address);
    const suppressionId = found.suppression?.id ?? null;
    this.#recordAudit('lookup_mail_suppression', validReason, {
      detail: { addressRef: found.addressRef, suppressionId, softBounces: found.softBounces },
    });
    return found;
  }

  async suppressMailAddress(address: string, reason: string): Promise<MailSuppression> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const { suppression, added } = await suppressByHand(this.#world, address);
    this.#recordAudit('suppress_mail_address', validReason, {
      detail: { addressRef: suppression.addressRef, suppressionId: suppression.id, added },
    });
    return suppression;
  }

  async liftMailSuppression(suppressionId: string, reason: string): Promise<MailSuppression> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const lifted = liftSuppression(this.#world, suppressionId);
    const detail = {
      addressRef: lifted.addressRef,
      suppressionId: lifted.id,
      suppressionReason: lifted.reason,
    };
    this.#recordAudit('lift_mail_suppression', validReason, { detail });
    return Promise.resolve(lifted);
  }

  async signupValve(): Promise<SignupValveState> {
    this.#requireStepUp();
    return Promise.resolve({ ...this.#world.signupValve });
  }

  async updateSignupValve(valve: SignupValve, reason: string): Promise<SignupValveState> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    this.#world.signupValve = { valve, updatedAt: this.#world.now() };
    this.#recordAudit('update_signup_valve', validReason, { detail: { valve } });
    return Promise.resolve({ ...this.#world.signupValve });
  }

  async listWaitlist(query: OperatorRegisterQuery = {}): Promise<WaitlistPage> {
    this.#requireStepUp();
    const page = paginateByCursor(this.#world.signupWaitlist, query);
    return Promise.resolve({ ...page, total: this.#world.signupWaitlist.length });
  }

  async eraseWaitlistEntry(entryId: string, reason: string): Promise<void> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    if (!(await eraseMemoryWaitlistEntry(this.#world, this.#userId, entryId)))
      fail(404, 'no such waitlist entry');
    this.#recordAudit('erase_waitlist_entry', validReason, { detail: { entryId } });
  }

  async listFeedback(query: OperatorRegisterQuery = {}): Promise<FeedbackPage> {
    this.#requireStepUp();
    return Promise.resolve(paginateByCursor(this.#world.feedbackSubmissions, query));
  }

  async deleteFeedbackEntry(feedbackId: string, reason: string): Promise<void> {
    this.#requireStepUp();
    const validReason = checkTextField('reason', reason, REASON_MAX_CHARS, true);
    const idx = this.#world.feedbackSubmissions.findIndex((e) => e.id === feedbackId);
    if (idx < 0) fail(404, 'no such feedback');
    this.#world.feedbackSubmissions.splice(idx, 1);
    this.#recordAudit('delete_feedback', validReason, { detail: { feedbackId } });
    return Promise.resolve();
  }
}
