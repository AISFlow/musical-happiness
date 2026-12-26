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

export class TodayItems {
  readonly #store: TodayHubStore;
  readonly #workspaceId: string;
  readonly #today: CalendarDate;
  #routines = $state.raw<readonly PlanRoutine[]>([]);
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

  /** What `key` is, or was while it was on today's list on this visit. */
  of(key: string): PlanItem | undefined {
    return this.list.find((item) => item.key === key) ?? this.#seen.get(key);
  }

  /** Whether `key` is on today's list now, and not done. */
  isOpen(key: string): boolean {
    return this.list.some((item) => item.key === key && !item.done);
  }

  /** Reads the routines of today; none for a guest, who may not read them. */
  async readRoutines(signal: AbortSignal): Promise<void> {
    const { workspace } = this.#store;
    const load = workspace.backend.routines;
    if (!load || isGuest(workspace)) return;
    try {
      const api = await load();
      const { routines } = await api.today(this.#workspaceId, signal);
      if (signal.aborted) return;
      this.#routines = routines.map(({ id, title, kind, targetValue, todayValue }) => ({
        id,
        title,
        done: isDone(kind, targetValue, todayValue),
      }));
      this.routinesFailed = false;
    } catch {
      if (!signal.aborted) this.routinesFailed = true;
    }
  }
}
