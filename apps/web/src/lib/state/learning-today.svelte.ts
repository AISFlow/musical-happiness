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
import { addDays, parseCalendarDate } from '../logic/dates.ts';
import { AS_RECORDED, lecturePaceKey, lecturePaceOf } from '../logic/lecture-pacing.ts';

import type { Courses, LearningTodayItem } from './course-types.ts';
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
    const courses = this.workspace.backend.course;
    if (!courses || this.#isClosed()) return;
    this.#reads += 1;
    const reading = this.#reads;
    this.status = 'loading';
    try {
      const data = await courses.learningToday(workspaceId);
      if (this.#isClosed() || reading !== this.#reads) return;
      this.today = data.today;
      this.todayUnits = data.todayUnits;
      this.overdueUnits = data.overdueUnits;
      this.status = 'ready';
    } catch (error) {
      if (this.#isClosed() || reading !== this.#reads) return;
      this.status = 'failed';
      this.workspace.report('load', error);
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
   * moved to today, and any later day takes it off this list.
   */
  async rescheduleUnit(
    item: LearningTodayItem,
    daysFromToday: number,
    workspaceId: string,
  ): Promise<boolean> {
    const today = parseCalendarDate(this.today);
    if (!today) return false;
    const plannedDate = addDays(today, daysFromToday);
    return this.#change(item, workspaceId, async (courses) => {
      await courses.putUnitSchedule(item.courseId, item.unitId, { plannedDate }, workspaceId);
      return daysFromToday === 0
        ? { ...item, myPlannedDate: plannedDate, effectiveDate: plannedDate }
        : undefined;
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
      if (this.status === 'loading') void this.load(workspaceId);
      return true;
    } catch (error) {
      if (!this.#isClosed()) this.workspace.report('save', error);
      return false;
    } finally {
      this.#changing.delete(item.unitId);
    }
  }
}
