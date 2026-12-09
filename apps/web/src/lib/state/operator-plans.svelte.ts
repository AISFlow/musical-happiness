/**
 * Reactive state of the `/admin` tab of the organizations' plans: the plan of the
 * organization the operator named, read, and set with a reason, which the server
 * records. It belongs to the `OperatorAdminStore`, which handles step-up, sign-out and
 * a missing admin role for it. Like that store, only the operator console imports it.
 */
import type { OperatorAdminApi } from './backend.ts';
import type {
  EntitlementGrantRequest,
  OperatorOrgEntitlements,
  OperatorProductStats,
  OperatorSecretModules,
  OperatorSecretModulesRequest,
} from './plan-types.ts';

/** What the owning store does for this one. */
export interface OperatorPlansHooks {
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
    this.secret = undefined;
    this.loading = true;
    this.error = undefined;
    try {
      const [plan, secret] = await Promise.all([
        this.#api.orgEntitlements(orgId),
        this.#api.orgSecretModules(orgId),
      ]);
      if (gen === this.#gen) [this.plan, this.secret] = [plan, secret];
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
    this.secret = undefined;
    this.loading = false;
    this.error = undefined;
  }

  /**
   * Sets the plan of the organization shown as `request` says, and shows it as set.
   * Rejects with what the server refused, for the form to say; undefined when the
   * owning store handled it, or the organization shown changed meanwhile.
   */
  async grant(request: EntitlementGrantRequest): Promise<OperatorOrgEntitlements | undefined> {
    const shown = this.plan;
    if (!shown) return undefined;
    const gen = this.#gen;
    let set: OperatorOrgEntitlements;
    try {
      set = await this.#api.grantOrgEntitlements(shown.orgId, request);
    } catch (error) {
      if (this.#hooks.intercept(error)) return undefined;
      throw error;
    }
    if (gen !== this.#gen) return undefined;
    this.plan = set;
    await this.#hooks.changed();
    return set;
  }

  /**
   * Turns the secret modules of the organization shown on or off as `request` says,
   * and shows them as set. Rejects with what the server refused, for the form to say;
   * undefined when the owning store handled it, or the organization shown changed.
   */
  async switchSecret(
    request: OperatorSecretModulesRequest,
  ): Promise<OperatorSecretModules | undefined> {
    const shown = this.secret;
    if (!shown) return undefined;
    const gen = this.#gen;
    let set: OperatorSecretModules;
    try {
      set = await this.#api.setOrgSecretModules(shown.orgId, request);
    } catch (error) {
      if (this.#hooks.intercept(error)) return undefined;
      throw error;
    }
    if (gen !== this.#gen) return undefined;
    this.secret = set;
    this.#hooks.secretSwitched?.();
    await this.#hooks.changed();
    return set;
  }

  /** Loads de-identified product daily statistics for `days` UTC calendar days. */
  async loadStats(days = this.statsDays): Promise<void> {
    const gen = ++this.#statsGen;
    if (days !== this.statsDays) {
      this.statsDays = days;
      this.statsLoaded = false;
      this.stats = undefined;
    }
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
