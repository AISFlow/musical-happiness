/**
 * The plan of one day in one workspace, kept in this browser for one reader
 * and the same in every tab. It holds what is planned by identifier alone
 * (`today-time-blocks.ts`).
 *
 * Where the browser keeps nothing (storage off, blocked or full) the plan is
 * this page's alone, and `kept` says so for the screen to tell the reader:
 * another tab's plan does not take its place then.
 */
import { on } from 'svelte/events';

import { forgetStored, readStoredJson, storedKeys, writeStored } from '$lib/device-storage.ts';
import { addDays, type CalendarDate } from '$lib/logic/dates.ts';
import { keptPlan, readPlan, type TimeBlock } from '$lib/logic/today-time-blocks.ts';

const PREFIX = 'fvoci:day-plan:';
/** Days a plan is kept past its own: a reader who flies west is on the day before again. */
const KEPT_DAYS = 2;

export interface PlanPlace {
  readonly userId: string;
  readonly workspaceId: string;
  readonly date: CalendarDate;
}

export class DayPlan {
  readonly place: PlanPlace;
  /** Whether the day had a plan as it was opened. */
  readonly startedPlanned: boolean;
  readonly #key: string;
  blocks = $state.raw<readonly TimeBlock[]>([]);
  /** Whether the browser has the plan as it is here. */
  kept = $state(true);

  constructor(place: PlanPlace) {
    this.place = place;
    this.#key = `${PREFIX}${place.userId}:${place.workspaceId}:${place.date}`;
    this.blocks = readPlan(readStoredJson(this.#key));
    this.startedPlanned = this.blocks.length > 0;
  }

  /**
   * The plan to change: the one the browser has, which another tab may have changed with the
   * word of it (`storage`) still to come; this page's own where the browser cannot tell.
   */
  #latest(): readonly TimeBlock[] {
    if (!this.kept) return this.blocks;
    const stored = readStoredJson(this.#key);
    if (stored !== undefined) return readPlan(stored);
    // Nothing read. The key is there but not readable, or taking away what is not there
    // fails as well: no storage to read. Else another tab took the last block off.
    const unreadable = storedKeys().includes(this.#key) || !writeStored(this.#key, null);
    return unreadable ? this.blocks : [];
  }

  change(edit: (blocks: readonly TimeBlock[]) => readonly TimeBlock[]): void {
    const latest = this.#latest();
    const next = edit(latest);
    if (next === latest) return;
    this.blocks = next;
    this.kept = writeStored(this.#key, next.length > 0 ? JSON.stringify(keptPlan(next)) : null);
  }

  /** Follows what other tabs make of the plan, and forgets this reader's old ones. */
  follow(): () => void {
    const oldest = addDays(this.place.date, -KEPT_DAYS);
    const mine = `${PREFIX}${this.place.userId}:`;
    forgetStored((key) => key.startsWith(mine) && key.slice(key.lastIndexOf(':') + 1) < oldest);
    return on(window, 'storage', (event) => {
      if (!this.kept || (event.key !== null && event.key !== this.#key)) return;
      this.blocks = readPlan(readStoredJson(this.#key));
    });
  }
}
