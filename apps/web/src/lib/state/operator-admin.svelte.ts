/**
 * Reactive state store for the `/admin` SaaS operator compliance console.
 * Kept out of `lib/state/index.ts` so non-admin users download zero bytes of it.
 */
import {
  isAdminRequired,
  isPasswordConfirmationRequired,
  isSignedOut,
  type AdminPrivilegeEntry,
  type OperatorAdminApi,
  type OperatorAuditEntry,
  type OperatorAuditInspectResult,
  type OperatorOverview,
  type OperatorPolicies,
  type OperatorSuspensionResult,
  type OperatorUserSummary,
  type PersonalDataPackage,
  type PrivacyDestructionEntry,
} from './backend.ts';

export type OperatorAdminStatus = 'loading' | 'stepUp' | 'ready' | 'forbidden' | 'failed';

export interface OperatorAdminShell {
  report(action: 'load', error: unknown): void;
  onPoliciesUpdated?(): void;
}

const REGISTER_PAGE_SIZE = 50;

export class OperatorAdminStore {
  readonly #api: OperatorAdminApi;
  readonly #shell: OperatorAdminShell | undefined;

  status = $state<OperatorAdminStatus>('loading');
  stepUpModal = $state(false);
  overview = $state.raw<OperatorOverview | undefined>(undefined);
  latestUninspectedId = $state<string | undefined>(undefined);

  searchResults = $state.raw<OperatorUserSummary[]>([]);
  searchQueried = $state(false);
  selectedUserId = $state<string | undefined>(undefined);

  auditEntries = $state.raw<OperatorAuditEntry[]>([]);
  auditNextBefore = $state<string | undefined>(undefined);
  auditUninspectedOnly = $state(false);
  auditLoading = $state(false);

  privilegeEntries = $state.raw<AdminPrivilegeEntry[]>([]);
  privilegeNextBefore = $state<string | undefined>(undefined);
  privilegeLoading = $state(false);

  destructionEntries = $state.raw<PrivacyDestructionEntry[]>([]);
  destructionNextBefore = $state<string | undefined>(undefined);
  destructionLoading = $state(false);

  readonly selectedUser = $derived<OperatorUserSummary | undefined>(
    this.searchResults.find((user) => user.id === this.selectedUserId),
  );

  #loadGen = 0;
  #searchGen = 0;
  #auditGen = 0;
  #privilegeGen = 0;
  #destructionGen = 0;

  constructor(api: OperatorAdminApi, shell?: OperatorAdminShell) {
    this.#api = api;
    this.#shell = shell;
  }

  #intercept(error: unknown, initialLoad = false): boolean {
    if (isPasswordConfirmationRequired(error)) {
      if (initialLoad || this.status !== 'ready') this.status = 'stepUp';
      else this.stepUpModal = true;
      return true;
    }
    if (isAdminRequired(error)) {
      this.status = 'forbidden';
      return true;
    }
    if (isSignedOut(error)) {
      this.#shell?.report('load', error);
      return true;
    }
    return false;
  }

  async load(): Promise<void> {
    const gen = ++this.#loadGen;
    this.status = 'loading';
    try {
      const overview = await this.#api.overview();
      if (gen !== this.#loadGen) return;
      this.overview = overview;
      this.latestUninspectedId = await this.#readLatestUninspected(overview, gen);
      if (gen !== this.#loadGen) return;
      this.status = 'ready';
    } catch (error) {
      if (gen !== this.#loadGen) return;
      if (!this.#intercept(error, true)) this.status = 'failed';
    }
  }

  async refreshOverview(): Promise<void> {
    const gen = ++this.#loadGen;
    try {
      const overview = await this.#api.overview();
      if (gen !== this.#loadGen) return;
      this.overview = overview;
      this.latestUninspectedId = await this.#readLatestUninspected(overview, gen);
    } catch (error) {
      if (gen === this.#loadGen) this.#intercept(error);
    }
  }

  async #readLatestUninspected(
    overview: OperatorOverview,
    gen: number,
  ): Promise<string | undefined> {
    if (overview.uninspectedAuditCount <= 0) return undefined;
    const page = await this.#api.listAudit({ limit: 1, uninspectedOnly: true });
    if (gen !== this.#loadGen) return undefined;
    return page.entries[0]?.id;
  }

  async afterStepUpConfirmed(): Promise<void> {
    this.stepUpModal = false;
    if (this.status !== 'ready') await this.load();
    else await this.refreshOverview();
  }

  async inspectAudit(note: string): Promise<OperatorAuditInspectResult | undefined> {
    const upToId = this.latestUninspectedId;
    if (!upToId) return undefined;
    try {
      const result = await this.#api.inspectAudit(upToId, note);
      await this.refreshOverview();
      if (this.auditEntries.length > 0) await this.loadAudit({ reset: true });
      return result;
    } catch (error) {
      if (this.#intercept(error)) return undefined;
      throw error;
    }
  }

  async updatePolicies(
    termsVersion: string,
    privacyVersion: string,
    reason: string,
  ): Promise<OperatorPolicies | undefined> {
    try {
      const updated = await this.#api.updatePolicies({ termsVersion, privacyVersion, reason });
      this.#shell?.onPoliciesUpdated?.();
      await this.refreshOverview();
      return updated;
    } catch (error) {
      if (this.#intercept(error)) return undefined;
      throw error;
    }
  }

  async searchUsers(query: string, reason: string): Promise<OperatorUserSummary[] | undefined> {
    const gen = ++this.#searchGen;
    try {
      const response = await this.#api.searchUsers(query, reason);
      if (gen !== this.#searchGen) return undefined;
      this.searchResults = response.users;
      this.searchQueried = true;
      if (!response.users.some((user) => user.id === this.selectedUserId)) {
        this.selectedUserId = response.users[0]?.id;
      }
      await this.refreshOverview();
      return response.users;
    } catch (error) {
      if (gen === this.#searchGen && this.#intercept(error)) return undefined;
      throw error;
    }
  }

  async exportPersonalDataPackage(
    userId: string,
    reason: string,
  ): Promise<PersonalDataPackage | undefined> {
    try {
      const pkg = await this.#api.personalDataPackage(userId, reason);
      await this.refreshOverview();
      return pkg;
    } catch (error) {
      if (this.#intercept(error)) return undefined;
      throw error;
    }
  }

  async setSuspension(
    userId: string,
    suspended: boolean,
    reason: string,
  ): Promise<OperatorSuspensionResult | undefined> {
    try {
      const result = await this.#api.setSuspension(userId, suspended, reason);
      this.searchResults = this.searchResults.map((user) =>
        user.id === userId
          ? {
              ...user,
              processingSuspendedAt: result.processingSuspendedAt ?? null,
              processingSuspendedReason: result.processingSuspendedReason ?? null,
            }
          : user,
      );
      await this.refreshOverview();
      return result;
    } catch (error) {
      if (this.#intercept(error)) return undefined;
      throw error;
    }
  }

  async verifyEmail(userId: string, reason: string): Promise<boolean> {
    try {
      await this.#api.verifyEmail(userId, reason);
      const now = Date.now();
      this.searchResults = this.searchResults.map((user) =>
        user.id === userId ? { ...user, emailVerifiedAt: user.emailVerifiedAt ?? now } : user,
      );
      await this.refreshOverview();
      return true;
    } catch (error) {
      if (this.#intercept(error)) return false;
      throw error;
    }
  }

  async eraseUser(userId: string, reason: string): Promise<boolean> {
    try {
      await this.#api.eraseUser(userId, reason);
      this.searchResults = this.searchResults.filter((user) => user.id !== userId);
      if (this.selectedUserId === userId) this.selectedUserId = this.searchResults[0]?.id;
      await this.refreshOverview();
      if (this.destructionEntries.length > 0) await this.loadDestructions({ reset: true });
      return true;
    } catch (error) {
      if (this.#intercept(error)) return false;
      throw error;
    }
  }

  async releaseOrgSso(orgId: string, reason: string): Promise<boolean> {
    try {
      await this.#api.releaseOrgSso(orgId, reason);
      await this.refreshOverview();
      return true;
    } catch (error) {
      if (this.#intercept(error)) return false;
      throw error;
    }
  }

  async loadAudit(options: { reset?: boolean; uninspectedOnly?: boolean } = {}): Promise<void> {
    const gen = ++this.#auditGen;
    const reset = options.reset ?? true;
    if (options.uninspectedOnly !== undefined) this.auditUninspectedOnly = options.uninspectedOnly;
    const before = reset ? undefined : this.auditNextBefore;
    this.auditLoading = true;
    try {
      const page = await this.#api.listAudit({
        limit: REGISTER_PAGE_SIZE,
        before,
        uninspectedOnly: this.auditUninspectedOnly,
      });
      if (gen !== this.#auditGen) return;
      this.auditEntries = reset ? page.entries : [...this.auditEntries, ...page.entries];
      this.auditNextBefore = page.nextBefore ?? undefined;
    } catch (error) {
      if (gen === this.#auditGen && !this.#intercept(error)) throw error;
    } finally {
      if (gen === this.#auditGen) this.auditLoading = false;
    }
  }

  async loadPrivileges(options: { reset?: boolean } = {}): Promise<void> {
    const gen = ++this.#privilegeGen;
    const reset = options.reset ?? true;
    const before = reset ? undefined : this.privilegeNextBefore;
    this.privilegeLoading = true;
    try {
      const page = await this.#api.listPrivileges({ limit: REGISTER_PAGE_SIZE, before });
      if (gen !== this.#privilegeGen) return;
      this.privilegeEntries = reset ? page.entries : [...this.privilegeEntries, ...page.entries];
      this.privilegeNextBefore = page.nextBefore ?? undefined;
      await this.refreshOverview();
    } catch (error) {
      if (gen === this.#privilegeGen && !this.#intercept(error)) throw error;
    } finally {
      if (gen === this.#privilegeGen) this.privilegeLoading = false;
    }
  }

  async loadDestructions(options: { reset?: boolean } = {}): Promise<void> {
    const gen = ++this.#destructionGen;
    const reset = options.reset ?? true;
    const before = reset ? undefined : this.destructionNextBefore;
    this.destructionLoading = true;
    try {
      const page = await this.#api.listDestructions({ limit: REGISTER_PAGE_SIZE, before });
      if (gen !== this.#destructionGen) return;
      this.destructionEntries = reset
        ? page.entries
        : [...this.destructionEntries, ...page.entries];
      this.destructionNextBefore = page.nextBefore ?? undefined;
    } catch (error) {
      if (gen === this.#destructionGen && !this.#intercept(error)) throw error;
    } finally {
      if (gen === this.#destructionGen) this.destructionLoading = false;
    }
  }
}
