/**
 * The calendar of a diary: the written days of the month it shows, each with
 * its mood, and the runs of written days that the days written in a row are
 * counted by (`logic/diary-streak.ts`, on the reader's today).
 *
 * The month is asked for alone (`Diaries.days`), the runs of the diary at once
 * (`Diaries.runs`): neither reads an entry. Loaded months are kept in a small
 * per-month reactive cache so concurrent calendars (the docked rail and the
 * header popover) keep independent month cursors without erasing each other's
 * markers. What changes in the diary is heard by its store (`DiaryStore`) and
 * passed on here: an entry made or changed updates every cached month holding
 * its date, and the runs are read again when a day is written that no run
 * holds, or an entry is deleted.
 */
import { SvelteMap } from 'svelte/reactivity';

import { calendarDate, type CalendarDate } from '../logic/dates.ts';
import { isBackendError } from './backend.ts';
import type { DiaryDay, DiaryEntry, DiaryRun } from './diary-types.ts';
import type { Workspace } from './workspace.svelte.ts';

/** What the calendar needs of its diary's store. */
export interface CalendarHost {
  readonly workspace: Workspace;
  readonly diaryId: string;
}

/** The first and the last day of the month of `date`. */
export function monthAround(date: CalendarDate): { from: CalendarDate; to: CalendarDate } {
  const [year, month] = [Number(date.slice(0, 4)), Number(date.slice(5, 7))];
  return { from: calendarDate(year, month, 1), to: calendarDate(year, month + 1, 0) };
}

const MAX_CACHED_MONTHS = 24;

function upsertMonthDays(
  current: readonly DiaryDay[],
  monthStart: CalendarDate,
  entries: readonly DiaryEntry[],
): readonly DiaryDay[] {
  const { from, to } = monthAround(monthStart);
  let days = current;
  for (const entry of entries) {
    if (entry.date >= from && entry.date <= to) {
      const day: DiaryDay = { date: entry.date, entryId: entry.id, mood: entry.mood };
      days = [...days.filter((one) => one.date !== entry.date), day].sort((first, second) =>
        first.date.localeCompare(second.date),
      );
    }
  }
  return days;
}

export class DiaryCalendar {
  readonly #host: CalendarHost;

  /** The first day of the last month asked for; undefined before one is. */
  month = $state.raw<CalendarDate | undefined>(undefined);
  /** The written days of `month`, the earliest first. */
  days = $state.raw<readonly DiaryDay[]>([]);
  /** Every run of written days of the diary, the earliest first. */
  runs = $state.raw<readonly DiaryRun[]>([]);
  /** The runs were read: until then the counts are not known. */
  counted = $state(false);
  /** Incremented whenever `resync()` invalidates cached months so mounted views re-read. */
  resyncVersion = $state(0);

  readonly #months = new SvelteMap<CalendarDate, readonly DiaryDay[]>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- per-month request counters, never rendered
  readonly #monthReads = new Map<CalendarDate, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- per-month realtime mutation epochs, never rendered
  readonly #monthMutations = new Map<CalendarDate, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- ref-counted mounted calendar months protected from eviction
  readonly #pinned = new Map<CalendarDate, number>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- in-flight month dedupe set, never rendered
  readonly #pendingMonths = new Set<CalendarDate>();
  #deleteEpoch = 0;
  #counting: Promise<void> | undefined;
  #closed = false;
  #countAgain = false;
  /** `resync` asked for a count while one was on its way: retry even if that one fails. */
  #resyncCount = false;
  /** The last count was refused: wait for `resync` instead of asking again on every edit. */
  #refused = false;

  constructor(host: CalendarHost) {
    this.#host = host;
  }

  #isClosed(): boolean {
    return this.#closed;
  }

  /** Stops accepting in-flight read results, retries, or load-error reports after teardown. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#resyncCount = false;
    this.#countAgain = false;
    this.#pendingMonths.clear();
    this.resyncVersion += 1;
  }

  /** Whether the month holding `date` is already cached. */
  hasMonth(date: CalendarDate): boolean {
    return this.#months.has(monthAround(date).from);
  }

  /** Protects the month holding `date` from cache eviction while a calendar view displays it. */
  pinMonth(date: CalendarDate): () => void {
    const { from } = monthAround(date);
    this.#pinned.set(from, (this.#pinned.get(from) ?? 0) + 1);
    return () => {
      const remaining = (this.#pinned.get(from) ?? 0) - 1;
      if (remaining > 0) this.#pinned.set(from, remaining);
      else this.#pinned.delete(from);
    };
  }

  /** Reads the month holding `date` only when it is neither cached nor already in flight. */
  ensureMonth(date: CalendarDate): void {
    if (this.#isClosed()) return;
    const { from } = monthAround(date);
    if (this.#months.has(from) || this.#pendingMonths.has(from)) return;
    void this.showMonth(from);
  }

  /** Written days cached for the month holding `date` (falls back to `days` when active). */
  daysOf(date: CalendarDate): readonly DiaryDay[] {
    const { from } = monthAround(date);
    return this.#months.get(from) ?? (this.month === from ? this.days : []);
  }

  /** Shows the month of `date`: its written days are read and cached by month. */
  async showMonth(date: CalendarDate): Promise<void> {
    if (this.#isClosed()) return;
    const { from, to } = monthAround(date);
    if (this.month !== from) [this.month, this.days] = [from, this.#months.get(from) ?? []];
    await this.#readMonth(from, to, true);
  }

  async #readMonth(from: CalendarDate, to: CalendarDate, allowRetry: boolean): Promise<void> {
    if (this.#isClosed()) return;
    const diaries = this.#host.workspace.backend.diary;
    if (!diaries) return;
    const reading = (this.#monthReads.get(from) ?? 0) + 1;
    this.#monthReads.set(from, reading);
    this.#pendingMonths.add(from);
    const sync = this.resyncVersion;
    const mutation = this.#monthMutations.get(from) ?? 0;
    const deletes = this.#deleteEpoch;
    let retry = false;
    try {
      const days = await diaries.days(this.#host.diaryId, from, to);
      if (
        this.#isClosed() ||
        this.#monthReads.get(from) !== reading ||
        this.resyncVersion !== sync
      ) {
        return;
      }
      if ((this.#monthMutations.get(from) ?? 0) !== mutation || this.#deleteEpoch !== deletes) {
        retry = allowRetry;
      } else {
        this.#months.set(from, days);
        if (this.#months.size > MAX_CACHED_MONTHS) {
          for (const key of this.#months.keys()) {
            if (key !== from && key !== this.month && !this.#pinned.has(key)) {
              this.#months.delete(key);
              break;
            }
          }
        }
        if (this.month === from) this.days = days;
      }
    } catch (error) {
      if (!this.#isClosed()) this.#failed(error);
    } finally {
      if (this.#monthReads.get(from) === reading) this.#pendingMonths.delete(from);
    }
    if (retry && !this.#isClosed()) await this.#readMonth(from, to, false);
  }

  /** Reads the runs; asked again while they are read, they are read once more after. */
  count(force = false): Promise<void> {
    if (this.#isClosed()) return Promise.resolve();
    if (this.#counting) {
      if (force) this.#resyncCount = true;
      else this.#countAgain = true;
      return this.#counting;
    }
    this.#counting = this.#count().finally(() => {
      this.#counting = undefined;
      const retry =
        !this.#isClosed() && (this.#resyncCount || (this.#countAgain && !this.#refused));
      this.#resyncCount = false;
      this.#countAgain = false;
      if (retry) void this.count();
    });
    return this.#counting;
  }

  async #count(): Promise<void> {
    if (this.#isClosed()) return;
    const diaries = this.#host.workspace.backend.diary;
    if (!diaries) return;
    try {
      const runs = await diaries.runs(this.#host.diaryId);
      if (this.#isClosed()) return;
      [this.runs, this.counted, this.#refused] = [runs, true, false];
    } catch (error) {
      if (this.#isClosed()) return;
      this.#refused = true;
      this.#failed(error);
    }
  }

  /** Entries made or changed: their days, and the runs where a day no run holds is written. */
  heard(entries: readonly DiaryEntry[]): void {
    if (this.#isClosed()) return;
    for (const entry of entries) {
      const { from } = monthAround(entry.date);
      this.#monthMutations.set(from, (this.#monthMutations.get(from) ?? 0) + 1);
    }
    for (const [monthStart, current] of this.#months) {
      const updated = upsertMonthDays(current, monthStart, entries);
      if (updated !== current) this.#months.set(monthStart, updated);
    }
    if (this.month) {
      const days = upsertMonthDays(this.days, this.month, entries);
      if (days !== this.days) this.days = days;
    }
    const held = (date: CalendarDate): boolean =>
      this.runs.some((run) => run.from <= date && date <= run.to);
    // Being read: read again after, not to miss what was heard. A count refused
    // waits for what is missed to be read (`resync`), not for every key typed.
    if (
      this.#counting ||
      (this.counted && !this.#refused && entries.some((entry) => !held(entry.date)))
    ) {
      void this.count();
    }
  }

  /** Blocks of the diary deleted: an entry's day is no longer written. */
  heardDeleted(blockIds: readonly string[]): void {
    if (this.#isClosed()) return;
    if (blockIds.length > 0) this.#deleteEpoch += 1;
    for (const [monthStart, current] of this.#months) {
      const filtered = current.filter((day) => !blockIds.includes(day.entryId));
      if (filtered.length !== current.length) this.#months.set(monthStart, filtered);
    }
    const days = this.days.filter((day) => !blockIds.includes(day.entryId));
    if (days.length !== this.days.length) this.days = days;
    if (!this.#refused) void this.count();
  }

  /** What was missed is read again. */
  resync(): void {
    if (this.#isClosed()) return;
    const active = this.month;
    this.#months.clear();
    this.#pendingMonths.clear();
    this.resyncVersion += 1;
    if (active) void this.showMonth(active);
    void this.count(true);
  }

  #failed(error: unknown): void {
    if (this.#isClosed()) return;
    // A diary not there says so on its page (`DiaryStore.missing`).
    if (isBackendError(error) && (error.status === 404 || error.status === 403)) return;
    this.#host.workspace.report('load', error);
  }
}
