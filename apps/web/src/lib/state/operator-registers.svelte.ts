/**
 * The registers of the operator console, each read a page at a time, the newest first: what
 * operators did, who was given the admin role, and what was destroyed. A register read anew
 * drops the answer of a reading before it. `OperatorAdminStore` adds the rest of the console.
 */
import type {
  AdminPrivilegeEntry,
  OperatorAdminApi,
  OperatorAuditEntry,
  PrivacyDestructionEntry,
} from './backend.ts';

const REGISTER_PAGE_SIZE = 50;

export abstract class OperatorRegisters {
  readonly #api: OperatorAdminApi;

  auditEntries = $state.raw<OperatorAuditEntry[]>([]);
  auditNextBefore = $state<string | undefined>(undefined);
  auditUninspectedOnly = $state(false);
  auditLoading = $state(false);
  auditError = $state.raw<unknown>(undefined);
  auditLoaded = false;

  privilegeEntries = $state.raw<AdminPrivilegeEntry[]>([]);
  privilegeNextBefore = $state<string | undefined>(undefined);
  privilegeLoading = $state(false);
  privilegeError = $state.raw<unknown>(undefined);
  privilegesLoaded = false;

  destructionEntries = $state.raw<PrivacyDestructionEntry[]>([]);
  destructionNextBefore = $state<string | undefined>(undefined);
  destructionLoading = $state(false);
  destructionError = $state.raw<unknown>(undefined);
  destructionsLoaded = false;

  #auditGen = 0;
  #privilegeGen = 0;
  #destructionGen = 0;

  constructor(api: OperatorAdminApi) {
    this.#api = api;
  }

  /** True when `error` asked for step-up, sign-in, or the admin role and was handled. */
  protected abstract intercept(error: unknown): boolean;

  abstract refreshOverview(): Promise<void>;

  async loadAudit(options: { reset?: boolean; uninspectedOnly?: boolean } = {}): Promise<void> {
    const gen = ++this.#auditGen;
    const reset = options.reset ?? true;
    const nextUninspectedOnly = options.uninspectedOnly ?? this.auditUninspectedOnly;
    const before = reset ? undefined : this.auditNextBefore;
    this.auditLoading = true;
    this.auditError = undefined;
    try {
      const page = await this.#api.listAudit({
        limit: REGISTER_PAGE_SIZE,
        before,
        uninspectedOnly: nextUninspectedOnly,
      });
      if (gen !== this.#auditGen) return;
      this.auditUninspectedOnly = nextUninspectedOnly;
      this.auditEntries = reset ? page.entries : [...this.auditEntries, ...page.entries];
      this.auditNextBefore = page.nextBefore ?? undefined;
      this.auditLoaded = true;
    } catch (error) {
      if (gen === this.#auditGen) {
        if (reset) this.auditLoaded = false;
        if (!this.intercept(error)) {
          this.auditError = error;
          throw error;
        }
      }
    } finally {
      if (gen === this.#auditGen) this.auditLoading = false;
    }
  }

  async loadPrivileges(options: { reset?: boolean } = {}): Promise<void> {
    const gen = ++this.#privilegeGen;
    const reset = options.reset ?? true;
    const before = reset ? undefined : this.privilegeNextBefore;
    this.privilegeLoading = true;
    this.privilegeError = undefined;
    try {
      const page = await this.#api.listPrivileges({ limit: REGISTER_PAGE_SIZE, before });
      if (gen !== this.#privilegeGen) return;
      this.privilegeEntries = reset ? page.entries : [...this.privilegeEntries, ...page.entries];
      this.privilegeNextBefore = page.nextBefore ?? undefined;
      this.privilegesLoaded = true;
      await this.refreshOverview();
    } catch (error) {
      if (gen === this.#privilegeGen) {
        if (reset) this.privilegesLoaded = false;
        if (!this.intercept(error)) {
          this.privilegeError = error;
          throw error;
        }
      }
    } finally {
      if (gen === this.#privilegeGen) this.privilegeLoading = false;
    }
  }

  async loadDestructions(options: { reset?: boolean } = {}): Promise<void> {
    const gen = ++this.#destructionGen;
    const reset = options.reset ?? true;
    const before = reset ? undefined : this.destructionNextBefore;
    this.destructionLoading = true;
    this.destructionError = undefined;
    try {
      const page = await this.#api.listDestructions({ limit: REGISTER_PAGE_SIZE, before });
      if (gen !== this.#destructionGen) return;
      this.destructionEntries = reset
        ? page.entries
        : [...this.destructionEntries, ...page.entries];
      this.destructionNextBefore = page.nextBefore ?? undefined;
      this.destructionsLoaded = true;
    } catch (error) {
      if (gen === this.#destructionGen) {
        if (reset) this.destructionsLoaded = false;
        if (!this.intercept(error)) {
          this.destructionError = error;
          throw error;
        }
      }
    } finally {
      if (gen === this.#destructionGen) this.destructionLoading = false;
    }
  }
}
