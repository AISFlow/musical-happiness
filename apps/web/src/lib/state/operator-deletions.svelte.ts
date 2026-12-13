/**
 * Reactive state for the `/admin` pending organization deletions list
 * (`GET /api/v1/operator/organizations/pending-deletions`), cursor-paged by
 * `(purgeDueAt ASC, orgId ASC)`. Owned by `OperatorAdminStore`, which handles
 * step-up, sign-out, and missing admin role interception.
 */
import type { OperatorAdminApi, PendingOrgDeletion } from './backend.ts';

const PAGE_SIZE = 50;

function mergePendingDeletions(
  existing: readonly PendingOrgDeletion[],
  incoming: readonly PendingOrgDeletion[],
): PendingOrgDeletion[] {
  const merged = [...existing];
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- local non-reactive dedupe index inside pure helper
  const indexById = new Map(merged.map((entry, idx) => [entry.orgId, idx]));
  for (const entry of incoming) {
    const prev = indexById.get(entry.orgId);
    if (prev === undefined) {
      indexById.set(entry.orgId, merged.length);
      merged.push(entry);
    } else {
      merged[prev] = entry;
    }
  }
  return merged;
}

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
      this.entries = mergePendingDeletions(reset ? [] : this.entries, page.entries);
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

  /**
   * Re-reads live pending deletions before confirming a purge so a cancelled or
   * rescheduled deletion cannot be purged from a stale dialog.
   */
  async verifyUnchanged(
    selected: PendingOrgDeletion,
  ): Promise<'unchanged' | 'changed' | 'intercepted'> {
    if (!this.#api.listPendingOrgDeletions) return 'unchanged';
    let cursor: string | undefined;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- local loop guard, never reactive
    const seenCursors = new Set<string>();
    for (;;) {
      let page;
      try {
        page = await this.#api.listPendingOrgDeletions({ limit: PAGE_SIZE, cursor });
      } catch (error) {
        if (this.#hooks.intercept(error)) return 'intercepted';
        throw error;
      }
      const match = page.entries.find((entry) => entry.orgId === selected.orgId);
      if (match) {
        return match.requestedAt === selected.requestedAt &&
          match.purgeDueAt === selected.purgeDueAt
          ? 'unchanged'
          : 'changed';
      }
      const next = page.nextCursor ?? undefined;
      if (!next || seenCursors.has(next)) return 'changed';
      seenCursors.add(next);
      cursor = next;
    }
  }
}
