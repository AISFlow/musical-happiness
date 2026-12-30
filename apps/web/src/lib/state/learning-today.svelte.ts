/**
 * Reactive store for the workspace "Today's learning" feed
 * (`GET /w/{workspaceId}/learning/today`).
 *
 * Lists the caller's incomplete overdue units (sorted by effective date asc)
 * and incomplete units due today across all enrolled live courses, and lets the
 * learner mark any item complete, or give it another day, directly from the list.
 */
import { SvelteSet } from 'svelte/reactivity';

import { readStoredJson, writeStored } from '../device-storage.ts';
import { todayInTimeZone } from '../logic/course-schedule.ts';
import { addDays, parseCalendarDate, type CalendarDate } from '../logic/dates.ts';
import { AS_RECORDED, lecturePaceKey, lecturePaceOf } from '../logic/lecture-pacing.ts';

import type { Courses, LearningTodayItem } from './course-types.ts';
import { scheduleTimeZone } from './schedule-day.svelte.ts';
import type { LoadStatus, Workspace } from './workspace.svelte.ts';

export class LearningTodayStore {
  readonly workspace: Workspace;

  status = $state<LoadStatus>('idle');
  today = $state('');
  todayUnits = $state.raw<LearningTodayItem[]>([]);
  overdueUnits = $state.raw<LearningTodayItem[]>([]);
  /** The units with a write of theirs on its way: completed, or given another day. */
  readonly #changing = new SvelteSet<string>();
  readonly #paceKey = $derived.by(() => lecturePaceKey(this.workspace.me?.id ?? '', 'today'));
  #speed = $derived(lecturePaceOf(readStoredJson(this.#paceKey)).speed);
  #reads = 0;
  /** Readings under way. */
  #reading = 0;
  #closed = false;

  constructor(workspace: Workspace) {
    this.workspace = workspace;
  }

  isChanging(unitId: string): boolean {
    return this.#changing.has(unitId);
  }

  /** How fast the reader plays the lectures of a day, as this browser keeps it. */
  get speed(): number {
    return this.#speed;
  }

  setSpeed(speed: number): void {
    this.#speed = speed;
    if (this.workspace.me) writeStored(this.#paceKey, JSON.stringify({ ...AS_RECORDED, speed }));
  }

  #isClosed(): boolean {
    return this.#closed;
  }

  close(): void {
    this.#closed = true;
    this.#reads += 1;
  }

  async load(workspaceId: string): Promise<void> {
    if (!this.workspace.backend.course || this.#isClosed()) return;
    this.status = 'loading';
    await this.#read(workspaceId, (error) => {
      this.status = 'failed';
      this.workspace.report('load', error);
    });
  }

  /** Reads the list again behind the one shown, which stays where that cannot be. */
  async refresh(workspaceId: string): Promise<void> {
    if (this.status !== 'ready') return this.load(workspaceId);
    await this.#read(workspaceId, (error) => {
      this.workspace.ends(error, true);
    });
  }

  /** The day the list read is of, whether or not a later reading took its place. */
  async #read(
    workspaceId: string,
    onFailed: (error: unknown) => void,
  ): Promise<CalendarDate | undefined> {
    const courses = this.workspace.backend.course;
    if (!courses || this.#isClosed()) return undefined;
    this.#reads += 1;
    const reading = this.#reads;
    this.#reading += 1;
    try {
      const data = await courses.learningToday(workspaceId);
      if (this.#isClosed()) return undefined;
      if (reading === this.#reads) {
        this.today = data.today;
        this.todayUnits = data.todayUnits;
        this.overdueUnits = data.overdueUnits;
        this.status = 'ready';
      }
      return parseCalendarDate(data.today);
    } catch (error) {
      if (!this.#isClosed() && reading === this.#reads) onFailed(error);
      return undefined;
    } finally {
      this.#reading -= 1;
    }
  }

  completeUnit(item: LearningTodayItem, workspaceId: string): Promise<boolean> {
    return this.#change(item, workspaceId, async (courses) => {
      await courses.putUnitProgress(item.courseId, item.unitId, { completed: true }, workspaceId);
      return undefined;
    });
  }

  /**
   * Gives a unit a day of the reader's own, counted from today: today's units keep the one
   * moved to today, and any later day takes it off this list. The day given; undefined (told)
   * where it was not.
   */
  async rescheduleUnit(
    item: LearningTodayItem,
    daysFromToday: number,
    workspaceId: string,
  ): Promise<CalendarDate | undefined> {
    const today = await this.#currentToday(workspaceId);
    if (!today) return undefined;
    const plannedDate = addDays(today, daysFromToday);
    const isGiven = await this.#change(item, workspaceId, async (courses) => {
      const { plannedDate: myPlannedDate, lastPosition } = await courses.putUnitSchedule(
        item.courseId,
        item.unitId,
        { plannedDate },
        workspaceId,
      );
      // The answer has where the reader stopped by now: the list may be of before that.
      return daysFromToday === 0
        ? { ...item, myPlannedDate, effectiveDate: plannedDate, lastPosition }
        : undefined;
    });
    return isGiven ? plannedDate : undefined;
  }

  /**
   * The day the server calls today: the list is read again first where the reader's day is
   * another than the one it is of, as after a midnight.
   */
  async #currentToday(workspaceId: string): Promise<CalendarDate | undefined> {
    const now = todayInTimeZone(Date.now(), scheduleTimeZone(this.workspace));
    if (now === this.today) return now;
    return this.#read(workspaceId, (error) => {
      this.workspace.report('save', error);
    });
  }

  /** Writes a change of `item`, then has it leave the lists, but for what is left of it today. */
  async #change(
    item: LearningTodayItem,
    workspaceId: string,
    write: (courses: Courses) => Promise<LearningTodayItem | undefined>,
  ): Promise<boolean> {
    const courses = this.workspace.backend.course;
    if (!courses || this.#isClosed() || this.#changing.has(item.unitId)) return false;
    this.#changing.add(item.unitId);
    try {
      const left = await write(courses);
      if (this.#isClosed()) return false;
      const others = (one: LearningTodayItem): boolean => one.unitId !== item.unitId;
      this.todayUnits = [...this.todayUnits.filter(others), ...(left ? [left] : [])];
      this.overdueUnits = this.overdueUnits.filter(others);
      // A list asked for before the write may still have the unit where it was.
      if (this.#reading > 0) void this.refresh(workspaceId);
      return true;
    } catch (error) {
      if (!this.#isClosed()) this.workspace.report('save', error);
      return false;
    } finally {
      this.#changing.delete(item.unitId);
    }
  }
}
