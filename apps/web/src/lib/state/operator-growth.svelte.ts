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

  constructor(api: OperatorAdminApi, hooks: OperatorGrowthHooks) {
    this.#api = api;
    this.#hooks = hooks;
  }

  async load(): Promise<boolean> {
    const gen = ++this.#growthGen;
    this.loading = true;
    this.error = undefined;
    try {
      const [wl, fb] = await Promise.all([
        this.#api.listWaitlist?.({ limit: PAGE_SIZE }),
        this.#api.listFeedback?.({ limit: PAGE_SIZE }),
      ]);
      if (gen !== this.#growthGen) return false;
      if (wl) {
        this.waitlistEntries = wl.entries;
        this.waitlistTotal = wl.total;
        this.waitlistNextBefore = wl.nextBefore ?? undefined;
      }
      if (fb) {
        this.feedbackEntries = fb.entries;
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
    try {
      const page = await this.#api.listWaitlist({ limit: PAGE_SIZE, before });
      if (gen !== this.#growthGen) return false;
      this.waitlistEntries = appendUnique(this.waitlistEntries, page.entries);
      this.waitlistTotal = page.total;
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
      this.feedbackEntries = appendUnique(this.feedbackEntries, page.entries);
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
      this.feedbackEntries = this.feedbackEntries.filter((e) => e.id !== feedbackId);
    } catch (error) {
      if (!this.#hooks.intercept(error)) throw error;
    }
  }
}
