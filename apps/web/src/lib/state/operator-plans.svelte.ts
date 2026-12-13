/**
 * Reactive state of the `/admin` tab of the organizations' plans: the plan of the
 * organization the operator named, read, and set with a reason, which the server
 * records. It belongs to the `OperatorAdminStore`, which handles step-up, sign-out and
 * a missing admin role for it. Like that store, only the operator console imports it.
 */
import type { OperatorOpencodeApproval, OperatorOpencodeApprovalRequest } from './assistant.ts';
import type { OperatorAdminApi } from './backend.ts';
import type {
  EntitlementGrantRequest,
  OperatorOrgEntitlements,
  OperatorProductStats,
  OperatorSecretModules,
  OperatorSecretModulesRequest,
  PlanQuote,
  PlanQuoteRequest,
} from './plan-types.ts';

/** What the owning store does for this one. */
interface OperatorPlansHooks {
  /** True when `error` asked for step-up, sign-in or the admin role and was handled. */
  intercept(error: unknown): boolean;
  /** Called after a plan was set: the overview's counts of the records moved. */
  changed(): Promise<void>;
  /** Called after a secret module was switched: the workspaces list it. */
  secretSwitched?(): void;
}

export class OperatorPlansStore {
  readonly #api: OperatorAdminApi;
  readonly #hooks: OperatorPlansHooks;

  /** The plan read or set last, of the organization named last. */
  plan = $state.raw<OperatorOrgEntitlements | undefined>(undefined);
  /** Its OpenCode approval state, read with the plan. */
  opencode = $state.raw<OperatorOpencodeApproval | undefined>(undefined);
  /** Its secret modules, read with the plan; undefined while they are not. */
  secret = $state.raw<OperatorSecretModules | undefined>(undefined);
  loading = $state(false);
  error = $state.raw<unknown>(undefined);

  /** De-identified daily aggregate product statistics (last 30 days by default). */
  stats = $state.raw<OperatorProductStats | undefined>(undefined);
  statsDays = $state(30);
  statsLoading = $state(false);
  statsError = $state.raw<unknown>(undefined);
  statsLoaded = false;

  /** Moves with each organization named: an answer of one named before is dropped. */
  #gen = 0;
  #statsGen = 0;

  constructor(api: OperatorAdminApi, hooks: OperatorPlansHooks) {
    this.#api = api;
    this.#hooks = hooks;
  }

  /**
   * Reads the plan of `orgId`, in place of whatever was shown. A failure the owning
   * store does not handle is kept in `error`; a read overtaken by a later one changes
   * nothing.
   */
  async load(orgId: string): Promise<void> {
    const gen = ++this.#gen;
    this.plan = undefined;
    this.opencode = undefined;
    this.secret = undefined;
    this.loading = true;
    this.error = undefined;
    try {
      const [plan, secret, opencode] = await Promise.all([
        this.#api.orgEntitlements(orgId),
        this.#api.orgSecretModules(orgId),
        this.#api.orgOpencodeApproval
          ? this.#api.orgOpencodeApproval(orgId)
          : Promise.resolve(undefined),
      ]);
      if (gen === this.#gen) [this.plan, this.secret, this.opencode] = [plan, secret, opencode];
    } catch (error) {
      if (gen === this.#gen && !this.#hooks.intercept(error)) this.error = error;
    } finally {
      if (gen === this.#gen) this.loading = false;
    }
  }

  /** Forgets the plan shown: the organization named is another now. */
  forget(): void {
    this.#gen++;
    this.plan = undefined;
    this.opencode = undefined;
    this.secret = undefined;
    this.loading = false;
    this.error = undefined;
  }

  /**
   * Shows what a change of the organization shown set (`take`) once `sending` is answered,
   * and tells the owning store. Rejects with what the server refused, for the form to say;
   * undefined when the owning store handled it, or the organization shown changed meanwhile.
   */
  async #set<T>(sending: Promise<T>, take: (set: T) => void): Promise<T | undefined> {
    const gen = this.#gen;
    let set: T;
    try {
      set = await sending;
    } catch (error) {
      if (this.#hooks.intercept(error)) return undefined;
      throw error;
    }
    if (gen !== this.#gen) return undefined;
    take(set);
    await this.#hooks.changed();
    return set;
  }

  /** Records or updates the organization's written OpenCode approval. */
  async setOpencodeApproval(
    request: OperatorOpencodeApprovalRequest,
  ): Promise<OperatorOpencodeApproval | undefined> {
    const shown = this.opencode;
    if (!shown || !this.#api.setOrgOpencodeApproval) return undefined;
    return this.#set(this.#api.setOrgOpencodeApproval(shown.orgId, request), (set) => {
      this.opencode = set;
    });
  }

  /** Withdraws the organization's written OpenCode approval and disables OpenCode. */
  async withdrawOpencodeApproval(reason: string): Promise<OperatorOpencodeApproval | undefined> {
    const shown = this.opencode;
    if (!shown || !this.#api.withdrawOrgOpencodeApproval) return undefined;
    return this.#set(this.#api.withdrawOrgOpencodeApproval(shown.orgId, reason), (set) => {
      this.opencode = set;
    });
  }

  /** Sets the plan of the organization shown as `request` says, and shows it as set. */
  async grant(request: EntitlementGrantRequest): Promise<OperatorOrgEntitlements | undefined> {
    const shown = this.plan;
    if (!shown) return undefined;
    return this.#set(this.#api.grantOrgEntitlements(shown.orgId, request), (set) => {
      this.plan = set;
    });
  }

  /**
   * Requests a server-normalized plan quote without mutating the organization's plan.
   * Resolves to `undefined` when intercepted by step-up/auth hooks so the form can retry
   * once `OperatorAdminStore.stepUpRevision` advances.
   */
  quotePlan(request: PlanQuoteRequest): Promise<PlanQuote | undefined> {
    if (!this.#api.quotePlan) return Promise.resolve(undefined);
    return this.#api.quotePlan(request).catch((error: unknown) => {
      if (this.#hooks.intercept(error)) return undefined;
      throw error;
    });
  }

  /** Turns the secret modules of the organization shown on or off, and shows them as set. */
  async switchSecret(
    request: OperatorSecretModulesRequest,
  ): Promise<OperatorSecretModules | undefined> {
    const shown = this.secret;
    if (!shown) return undefined;
    return this.#set(this.#api.setOrgSecretModules(shown.orgId, request), (set) => {
      this.secret = set;
      this.#hooks.secretSwitched?.();
    });
  }

  /**
   * Loads de-identified product daily statistics for `days` UTC calendar days. They are
   * loaded once a read is answered: one refused for a step-up is read again after it.
   */
  async loadStats(days = this.statsDays): Promise<void> {
    const gen = ++this.#statsGen;
    this.statsLoaded = false;
    if (days !== this.statsDays) [this.statsDays, this.stats] = [days, undefined];
    this.statsLoading = true;
    this.statsError = undefined;
    try {
      const stats = await this.#api.productStats(days);
      if (gen === this.#statsGen) {
        this.stats = stats;
        this.statsLoaded = true;
      }
    } catch (error) {
      if (gen === this.#statsGen && !this.#hooks.intercept(error)) this.statsError = error;
    } finally {
      if (gen === this.#statsGen) this.statsLoading = false;
    }
  }
}
