/**
 * Reactive state for the `/admin` Growth tab: Signup Valve (`open | edu_and_invite | waitlist`),
 * paginated waitlist entries with PIPA erasure, and paginated native feedback submissions.
 * Owned by `OperatorAdminStore`, which intercepts step-up, sign-out, and admin-role errors.
 */
import type { FeedbackEntry, OperatorAdminApi, SignupValve, WaitlistEntry } from './backend.ts';

const PAGE_SIZE = 50;

export interface OperatorGrowthHooks {
  intercept(error: unknown): boolean;
  changed(): Promise<void>;
}

function appendUnique<T extends { id: string }>(
  existing: readonly T[],
  incoming: readonly T[],
): T[] {
  const seen = new Set(existing.map((item) => item.id));
  return [...existing, ...incoming.filter((item) => !seen.has(item.id))];
}

export class OperatorGrowthStore {
  readonly #api: OperatorAdminApi;
  readonly #hooks: OperatorGrowthHooks;

  waitlistEntries = $state.raw<WaitlistEntry[]>([]);
  waitlistTotal = $state(0);
  waitlistNextBefore = $state<string | undefined>(undefined);
  waitlistLoadingMore = $state(false);

  feedbackEntries = $state.raw<FeedbackEntry[]>([]);
  feedbackNextBefore = $state<string | undefined>(undefined);
  feedbackLoadingMore = $state(false);

  loading = $state(false);
  error = $state.raw<unknown>(undefined);
  loaded = false;

  #growthGen = 0;
  /** What this store erased: a read begun before the erasure does not bring it back. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- read only by the reads' answers, not rendered
  readonly #gone = new Set<string>();
  /**
   * How many waitlist entries this store has erased. A read begun before an erasure
   * answers a total that still counts the entry, wherever it is listed: the erasures
   * made while a read was out are taken off its total.
   */
  #waitlistErased = 0;

  constructor(api: OperatorAdminApi, hooks: OperatorGrowthHooks) {
    this.#api = api;
    this.#hooks = hooks;
  }

  async load(): Promise<boolean> {
    const gen = ++this.#growthGen;
    this.loading = true;
    // The pages being read belong to the generation just left: they no longer hold back
    // the next page of this one.
    this.waitlistLoadingMore = false;
    this.feedbackLoadingMore = false;
    this.error = undefined;
    const erased = this.#waitlistErased;
    try {
      const [wl, fb] = await Promise.all([
        this.#api.listWaitlist?.({ limit: PAGE_SIZE }),
        this.#api.listFeedback?.({ limit: PAGE_SIZE }),
      ]);
      if (gen !== this.#growthGen) return false;
      if (wl) {
        this.waitlistEntries = this.#kept(wl.entries);
        this.waitlistTotal = this.#totalSince(wl.total, erased);
        this.waitlistNextBefore = wl.nextBefore ?? undefined;
      }
      if (fb) {
        this.feedbackEntries = this.#kept(fb.entries);
        this.feedbackNextBefore = fb.nextBefore ?? undefined;
      }
      this.loaded = true;
      return true;
    } catch (error) {
      if (gen === this.#growthGen) {
        this.loaded = false;
        if (!this.#hooks.intercept(error)) this.error = error;
      }
      return false;
    } finally {
      if (gen === this.#growthGen) this.loading = false;
    }
  }

  async loadMoreWaitlist(): Promise<boolean> {
    const before = this.waitlistNextBefore;
    if (!before || this.loading || this.waitlistLoadingMore || !this.#api.listWaitlist) {
      return false;
    }
    const gen = this.#growthGen;
    this.waitlistLoadingMore = true;
    this.error = undefined;
    const erased = this.#waitlistErased;
    try {
      const page = await this.#api.listWaitlist({ limit: PAGE_SIZE, before });
      if (gen !== this.#growthGen) return false;
      this.waitlistEntries = appendUnique(this.waitlistEntries, this.#kept(page.entries));
      this.waitlistTotal = this.#totalSince(page.total, erased);
      this.waitlistNextBefore = page.nextBefore ?? undefined;
      return true;
    } catch (error) {
      if (gen === this.#growthGen && !this.#hooks.intercept(error)) {
        this.error = error;
      }
      return false;
    } finally {
      if (gen === this.#growthGen) this.waitlistLoadingMore = false;
    }
  }

  async loadMoreFeedback(): Promise<boolean> {
    const before = this.feedbackNextBefore;
    if (!before || this.loading || this.feedbackLoadingMore || !this.#api.listFeedback) {
      return false;
    }
    const gen = this.#growthGen;
    this.feedbackLoadingMore = true;
    this.error = undefined;
    try {
      const page = await this.#api.listFeedback({ limit: PAGE_SIZE, before });
      if (gen !== this.#growthGen) return false;
      this.feedbackEntries = appendUnique(this.feedbackEntries, this.#kept(page.entries));
      this.feedbackNextBefore = page.nextBefore ?? undefined;
      return true;
    } catch (error) {
      if (gen === this.#growthGen && !this.#hooks.intercept(error)) {
        this.error = error;
      }
      return false;
    } finally {
      if (gen === this.#growthGen) this.feedbackLoadingMore = false;
    }
  }

  async updateSignupValve(valve: SignupValve, reason: string): Promise<void> {
    if (!this.#api.updateSignupValve) return;
    try {
      await this.#api.updateSignupValve(valve, reason);
      await this.#hooks.changed();
    } catch (error) {
      if (!this.#hooks.intercept(error)) throw error;
    }
  }

  async eraseWaitlistEntry(entryId: string, reason: string): Promise<void> {
    if (!this.#api.eraseWaitlistEntry) return;
    try {
      await this.#api.eraseWaitlistEntry(entryId, reason);
      this.#gone.add(entryId);
      this.#waitlistErased += 1;
      this.waitlistEntries = this.waitlistEntries.filter((e) => e.id !== entryId);
      this.waitlistTotal = Math.max(0, this.waitlistTotal - 1);
      await this.#hooks.changed();
    } catch (error) {
      if (!this.#hooks.intercept(error)) throw error;
    }
  }

  async deleteFeedbackEntry(feedbackId: string, reason: string): Promise<void> {
    if (!this.#api.deleteFeedbackEntry) return;
    try {
      await this.#api.deleteFeedbackEntry(feedbackId, reason);
      this.#gone.add(feedbackId);
      this.feedbackEntries = this.feedbackEntries.filter((e) => e.id !== feedbackId);
    } catch (error) {
      if (!this.#hooks.intercept(error)) throw error;
    }
  }

  /**
   * The total a read answered, begun when this store had erased `erased` entries: less
   * the entries erased since, and never fewer than are listed.
   */
  #totalSince(total: number, erased: number): number {
    return Math.max(this.waitlistEntries.length, total - (this.#waitlistErased - erased));
  }

  #kept<T extends { id: string }>(entries: readonly T[]): T[] {
    return entries.filter((entry) => !this.#gone.has(entry.id));
  }
}
