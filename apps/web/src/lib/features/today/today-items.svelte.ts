/**
 * What the reader can plan and focus on today in the workspace they are in:
 * today's list, which the hub has read, and the workspace's routines, read
 * here. A thing done or moved leaves today's list; its name stays known for
 * the visit, so that its block still says what it was.
 */
import type { CalendarDate } from '$lib/logic/dates.ts';
import { isDone } from '$lib/logic/routine-days.ts';
import { planItems, type PlanItem, type PlanRoutine } from '$lib/logic/today-plan-items.ts';
import { isGuest } from '$lib/state/people.ts';
import type { TodayHubStore } from '$lib/state/today-hub.svelte.ts';

/** The pauses before the reads after a tap: its log is on its way, and nobody says when it is there. */
const LOOK_AGAIN_MS = [400, 1500, 5000, 15_000] as const;

/** What says that there is more of a kind than today's list holds. */
const HAS_MORE = {
  card: 'hasMoreCards',
  unit: 'hasMoreUnits',
  review: 'hasMoreReviews',
  meeting: 'hasMoreMeetings',
} as const;

const pause = (milliseconds: number, signal: AbortSignal): Promise<void> =>
  new Promise((resolve, reject) => {
    const timer = setTimeout(resolve, milliseconds);
    const stop = (): void => {
      clearTimeout(timer);
      reject(signal.reason as Error);
    };
    signal.addEventListener('abort', stop, { once: true });
  });

export class TodayItems {
  readonly #store: TodayHubStore;
  readonly #workspaceId: string;
  readonly #today: CalendarDate;
  #routines = $state.raw<readonly PlanRoutine[]>([]);
  /** The routines were read, or are not for this reader. */
  #routinesRead = $state(false);
  /** The taps whose logs the routines here have; undefined before they were read. */
  #tapsRead: number | undefined;
  /** The routines could not be read: they are missing from what can be planned. */
  routinesFailed = $state(false);
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- read where `list` is, which changes as it does
  readonly #seen = new Map<string, PlanItem>();

  readonly list = $derived.by<readonly PlanItem[]>(() => {
    const data = this.#store.data;
    if (!data) return [];
    const items = planItems(data, this.#routines, {
      workspaceId: this.#workspaceId,
      today: this.#today,
      timeZone: this.#store.workspace.regional.timeZone,
    });
    for (const item of items) this.#seen.set(item.key, item);
    return items;
  });

  constructor(store: TodayHubStore, workspaceId: string, today: CalendarDate) {
    this.#store = store;
    this.#workspaceId = workspaceId;
    this.#today = today;
  }

  /**
   * Whether today's things of `kind` are known: until then nothing can be said of one not there.
   * Nor where the list holds a part of them alone, as it does past its limit (`partial`).
   */
  listed(kind: PlanItem['kind']): 'yes' | 'partial' | 'loading' | 'failed' {
    const { data } = this.#store;
    if (!data) return this.#store.status === 'failed' ? 'failed' : 'loading';
    if (kind !== 'routine') return data[HAS_MORE[kind]] ? 'partial' : 'yes';
    if (this.#routinesRead) return 'yes';
    return this.routinesFailed ? 'failed' : 'loading';
  }

  /** What `key` is, or was while it was on today's list on this visit. */
  of(key: string): PlanItem | undefined {
    return this.list.find((item) => item.key === key) ?? this.#seen.get(key);
  }

  /** Whether `key` is on today's list now, and not done. */
  isOpen(key: string): boolean {
    return this.list.some((item) => item.key === key && !item.done);
  }

  /**
   * Reads the routines of today; none for a guest, who may not read them. After one more tap
   * (`taps`) it reads them a few times, as the log is answered to whoever sent it alone.
   */
  async readRoutines(signal: AbortSignal, taps: number): Promise<void> {
    const { workspace } = this.#store;
    const load = workspace.backend.routines;
    if (!load || isGuest(workspace)) {
      this.#routinesRead = true;
      return;
    }
    try {
      const api = await load();
      const isTapped = this.#tapsRead !== undefined && taps !== this.#tapsRead;
      for (const wait of isTapped ? LOOK_AGAIN_MS : [0]) {
        signal.throwIfAborted();
        if (wait > 0) await pause(wait, signal);
        const { routines } = await api.today(this.#workspaceId, signal);
        signal.throwIfAborted();
        this.#routines = routines.map(({ id, title, kind, targetValue, todayValue }) => ({
          id,
          title,
          done: isDone(kind, targetValue, todayValue),
        }));
        [this.#routinesRead, this.routinesFailed] = [true, false];
      }
      this.#tapsRead = taps;
    } catch {
      if (!signal.aborted) this.routinesFailed = true;
    }
  }
}
