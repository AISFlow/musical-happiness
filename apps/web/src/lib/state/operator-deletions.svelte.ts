/**
 * Reactive state for the `/admin` pending organization deletions list
 * (`GET /api/v1/operator/organizations/pending-deletions`), cursor-paged by
 * `(purgeDueAt ASC, orgId ASC)`. Owned by `OperatorAdminStore`, which handles
 * step-up, sign-out, and missing admin role interception.
 */
import type { OperatorAdminApi, PendingOrgDeletion } from './backend.ts';

const PAGE_SIZE = 50;

export interface OperatorPendingDeletionsHooks {
  /** True when `error` asked for step-up, sign-in, or the admin role and was handled. */
  intercept(error: unknown): boolean;
}

export class OperatorPendingDeletionsStore {
  readonly #api: OperatorAdminApi;
  readonly #hooks: OperatorPendingDeletionsHooks;

  entries = $state.raw<PendingOrgDeletion[]>([]);
  nextCursor = $state<string | undefined>(undefined);
  loading = $state(false);
  error = $state.raw<unknown>(undefined);
  loaded = false;

  #listGen = 0;

  constructor(api: OperatorAdminApi, hooks: OperatorPendingDeletionsHooks) {
    this.#api = api;
    this.#hooks = hooks;
  }

  /** Whether the backend exposes the pending organization deletions listing endpoint. */
  get available(): boolean {
    return typeof this.#api.listPendingOrgDeletions === 'function';
  }

  /**
   * Loads the first page (`reset: true`, default) or the next page via `nextCursor`.
   * Stale responses overtaken by a newer load are dropped; unhandled errors are stored
   * in `error` for the tab's inline alert + retry button.
   */
  async load(options: { reset?: boolean } = {}): Promise<boolean> {
    if (!this.#api.listPendingOrgDeletions) {
      this.loaded = true;
      return true;
    }
    const gen = ++this.#listGen;
    const reset = options.reset ?? true;
    const cursor = reset ? undefined : this.nextCursor;
    this.loading = true;
    this.error = undefined;
    try {
      const page = await this.#api.listPendingOrgDeletions({ limit: PAGE_SIZE, cursor });
      if (gen !== this.#listGen) return false;
      this.entries = reset ? page.entries : [...this.entries, ...page.entries];
      this.nextCursor = page.nextCursor ?? undefined;
      this.loaded = true;
      return true;
    } catch (error) {
      if (gen === this.#listGen) {
        if (reset) this.loaded = false;
        if (!this.#hooks.intercept(error)) this.error = error;
      }
      return false;
    } finally {
      if (gen === this.#listGen) this.loading = false;
    }
  }
}
