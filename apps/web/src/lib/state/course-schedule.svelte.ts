/**
 * Course study schedule, unit study amount/date metadata, shared & personal
 * manual redistribution, and per-unit personal planned dates for one open course
 * (`CourseStore`).
 *
 * Personal schedule writes never emit WebSocket events, so mutations reconcile
 * both `view` and `CourseProgress.myProgress` directly from the HTTP response.
 *
 * Two writes under way at once are answered in any order. The answer for one unit
 * that came across a write of the whole schedule may be older than what that one
 * left, so it is not shown: the schedule is read again. A read that a write came
 * across is dropped too, and asked for once more when the writes are over, for what
 * others changed is in no answer to a write.
 */
import { SvelteMap, SvelteSet } from 'svelte/reactivity';

import { todayInTimeZone } from '../logic/course-schedule.ts';
import { parseCalendarDate, type CalendarDate } from '../logic/dates.ts';

import type {
  CourseSchedule,
  CourseScheduleUpdate,
  CourseScheduleView,
  Courses,
  CourseUnit,
  RedistributeScheduleRequest,
  ScheduledUnit,
  UnitPatch,
  UnitProgress,
} from './course-types.ts';
import { isBackendError, type BackendError } from './problems.ts';
import { scheduleTimeZone } from './schedule-day.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

export interface CourseScheduleHost {
  readonly courseId: string;
  readonly workspace: Workspace;
  courses(): Courses;
  canEdit(): boolean;
  canTrack(): boolean;
  isClosed(): boolean;
  takeUnit(unit: CourseUnit): void;
  applyProgress(row: UnitProgress): void;
  refreshMine(): void;
  syncUnitDates(units: readonly ScheduledUnit[]): void;
}

export interface ScheduleWriteResult {
  ok: boolean;
  error?: BackendError;
}

function recount(view: CourseScheduleView, units: ScheduledUnit[]): CourseScheduleView {
  let todayCount = 0;
  let overdueCount = 0;
  for (const unit of units) {
    if (unit.overdue) overdueCount += 1;
    else if (!unit.completed && unit.effectiveDate === view.today) todayCount += 1;
  }
  return { ...view, units, todayCount, overdueCount };
}

export class CourseScheduleState {
  readonly #host: CourseScheduleHost;

  view = $state.raw<CourseScheduleView | null>(null);
  busy = $state(false);
  readonly #busyUnits = new SvelteSet<string>();
  #writeVersion = 0;
  #reads = 0;
  /** Writes of the whole schedule, counted as they begin and as they are answered. */
  #wholeWrites = 0;
  /** Reads under way, the ones a later read took the place of among them. */
  #reading = 0;
  /** A read was dropped, or not made: one is owed once nothing is written or held. */
  #owed = false;
  #holds = 0;

  readonly schedule = $derived<CourseSchedule | null>(this.view?.schedule ?? null);
  readonly today = $derived(this.view?.today ?? '');
  readonly todayCount = $derived(this.view?.todayCount ?? 0);
  readonly overdueCount = $derived(this.view?.overdueCount ?? 0);
  readonly byUnit = $derived.by(
    () => new SvelteMap((this.view?.units ?? []).map((item) => [item.unitId, item])),
  );
  /** How many units have a day. */
  readonly scheduledUnitCount = $derived(
    (this.view?.units ?? []).filter((unit) => unit.effectiveDate !== null).length,
  );
  /** Whether there is a schedule to show: a period, though nothing is in it yet, or a unit's day. */
  readonly isPlanned = $derived(this.schedule !== null || this.scheduledUnitCount > 0);

  constructor(host: CourseScheduleHost) {
    this.#host = host;
  }

  get writeVersion(): number {
    return this.#writeVersion;
  }

  take(view: CourseScheduleView | null, ifVersion?: number): void {
    if (ifVersion !== undefined && ifVersion !== this.#writeVersion) {
      this.#owed = true;
      this.#readOwed();
      return;
    }
    this.#reads += 1;
    this.view = view;
    // A read under way was asked for since: it may be of something newer.
    if (this.#reading > 0) this.#owed = true;
    this.#readOwed();
  }

  /** What is read from here on waits for the function returned, and is then read once. */
  hold(): () => void {
    this.#holds += 1;
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      this.#holds -= 1;
      this.#readOwed();
    };
  }

  /** Something was written: a read under way may be of before it. */
  #written(): void {
    this.#writeVersion += 1;
    this.#reads += 1;
    if (this.#reading > 0) this.#owed = true;
  }

  #readOwed(): void {
    if (!this.#owed || this.#holds > 0 || this.busy || this.#busyUnits.size > 0) return;
    void this.refresh();
  }

  clearMine(): void {
    this.#written();
    if (!this.view) return;
    const today = this.view.today;
    const units = this.view.units.map((unit) => {
      const effectiveDate = unit.scheduledDate;
      const overdue = effectiveDate !== null && effectiveDate < today;
      return {
        ...unit,
        myPlannedDate: null,
        effectiveDate,
        completed: false,
        overdue,
      };
    });
    this.view = recount(this.view, units);
  }

  unit(unitId: string): ScheduledUnit | undefined {
    return this.byUnit.get(unitId);
  }

  isUnitBusy(unitId: string): boolean {
    return this.#busyUnits.has(unitId);
  }

  /**
   * Whether a unit is being written. The reader's own days are not dealt out across that: the
   * day it gives the unit would hide the one being written, whichever is answered first.
   */
  get isWritingUnit(): boolean {
    return this.#busyUnits.size > 0;
  }

  reconcileCompletion(unitId: string, completed: boolean): void {
    this.#written();
    if (!this.view?.units.some((unit) => unit.unitId === unitId)) this.#owed ||= this.view !== null;
    this.#readOwed();
    if (!this.view) return;
    const today = this.view.today;
    const units = this.view.units.map((unit) => {
      if (unit.unitId !== unitId) return unit;
      const overdue = !completed && unit.effectiveDate !== null && unit.effectiveDate < today;
      return { ...unit, completed, overdue };
    });
    this.view = recount(this.view, units);
  }

  async refresh(): Promise<void> {
    if (this.#host.isClosed()) return;
    if (this.#holds > 0) {
      this.#owed = true;
      return;
    }
    try {
      await this.#read();
    } catch (error) {
      // A session or workspace that ended is left; else the schedule shown stays.
      this.#host.workspace.ends(error, true);
    }
  }

  /** What the server has now, shown unless something was written or read since it was asked. */
  async #read(): Promise<CourseScheduleView> {
    const version = this.#writeVersion;
    this.#owed = false;
    this.#reads += 1;
    const reading = this.#reads;
    this.#reading += 1;
    try {
      const next = await this.#host
        .courses()
        .schedule(this.#host.courseId, this.#host.workspace.info?.id);
      const isLatest = reading === this.#reads && version === this.#writeVersion;
      if (!this.#host.isClosed() && isLatest) this.view = next;
      return next;
    } finally {
      this.#reading -= 1;
    }
  }

  /**
   * The day the server calls today, to count a new date from: read again where the reader's
   * day is another than the one shown, as after a midnight. Undefined (told) if it cannot be.
   */
  async currentToday(): Promise<CalendarDate | undefined> {
    const { workspace } = this.#host;
    if (todayInTimeZone(Date.now(), scheduleTimeZone(workspace)) === this.today) {
      return parseCalendarDate(this.today);
    }
    try {
      const { today } = await this.#read();
      return this.#host.isClosed() ? undefined : parseCalendarDate(today);
    } catch (error) {
      if (!this.#host.isClosed()) workspace.report('save', error);
      return undefined;
    }
  }

  /** A write whose answer is the whole schedule; `taken` is told of it once it is shown. */
  async #writeWhole(
    write: (courses: Courses, workspaceId: string | undefined) => Promise<CourseScheduleView>,
    taken: (next: CourseScheduleView) => void,
  ): Promise<ScheduleWriteResult> {
    this.busy = true;
    this.#wholeWrites += 1;
    try {
      const next = await write(this.#host.courses(), this.#host.workspace.info?.id);
      if (this.#host.isClosed()) return { ok: false };
      this.#written();
      this.view = next;
      taken(next);
      return { ok: true };
    } catch (error) {
      if (isBackendError(error) && error.status === 400) return { ok: false, error };
      if (!this.#host.isClosed()) this.#host.workspace.report('save', error);
      return { ok: false };
    } finally {
      this.#wholeWrites += 1;
      this.busy = false;
      this.#readOwed();
    }
  }

  async saveSchedule(update: CourseScheduleUpdate): Promise<ScheduleWriteResult> {
    if (!this.#host.canEdit() || this.busy) return { ok: false };
    return this.#writeWhole(
      (courses, workspaceId) => courses.putSchedule(this.#host.courseId, update, workspaceId),
      (next) => {
        if (update.autoAssign) this.#host.syncUnitDates(next.units);
      },
    );
  }

  async deleteSchedule(): Promise<boolean> {
    if (!this.#host.canEdit() || this.busy) return false;
    this.busy = true;
    try {
      await this.#host.courses().deleteSchedule(this.#host.courseId, this.#host.workspace.info?.id);
      if (this.#host.isClosed()) return false;
      this.#written();
      if (this.view) this.view = { ...this.view, schedule: null };
      return true;
    } catch (error) {
      if (!this.#host.isClosed()) this.#host.workspace.report('save', error);
      return false;
    } finally {
      this.busy = false;
      this.#readOwed();
    }
  }

  async redistributeShared(
    request: RedistributeScheduleRequest = {},
  ): Promise<ScheduleWriteResult> {
    if (!this.#host.canEdit() || this.busy) return { ok: false };
    return this.#writeWhole(
      (courses, workspaceId) =>
        courses.redistributeSchedule(this.#host.courseId, request, workspaceId),
      (next) => {
        this.#host.syncUnitDates(next.units);
      },
    );
  }

  async redistributeMine(request: RedistributeScheduleRequest = {}): Promise<ScheduleWriteResult> {
    if (!this.#host.canTrack() || this.busy || this.isWritingUnit) return { ok: false };
    return this.#writeWhole(
      (courses, workspaceId) =>
        courses.redistributeMySchedule(this.#host.courseId, request, workspaceId),
      () => {
        this.#host.refreshMine();
      },
    );
  }

  /**
   * A write of one unit: `write` answers with what it leaves of the row and what else takes
   * the answer. Where the whole schedule was written meanwhile, neither is shown but read anew.
   */
  async #writeUnit(
    unitId: string,
    write: (
      courses: Courses,
    ) => Promise<{ row: (unit: ScheduledUnit) => ScheduledUnit; taken: () => void }>,
    isAllowed: () => boolean,
  ): Promise<ScheduleWriteResult> {
    if (!isAllowed() || this.#busyUnits.has(unitId)) return { ok: false };
    const wholeWrites = this.#wholeWrites;
    this.#busyUnits.add(unitId);
    try {
      const { row, taken } = await write(this.#host.courses());
      if (this.#host.isClosed() || !isAllowed()) return { ok: false };
      this.#written();
      if (wholeWrites !== this.#wholeWrites || wholeWrites % 2 === 1) {
        this.#owed = true;
        this.#host.refreshMine();
        return { ok: true };
      }
      taken();
      if (!this.view) return { ok: true };
      if (!this.view.units.some((unit) => unit.unitId === unitId)) this.#owed = true;
      const { today } = this.view;
      const units = this.view.units.map((unit) => {
        if (unit.unitId !== unitId) return unit;
        const next = row(unit);
        const effectiveDate = next.myPlannedDate ?? next.scheduledDate;
        const overdue = !unit.completed && effectiveDate !== null && effectiveDate < today;
        return { ...next, effectiveDate, overdue };
      });
      this.view = recount(this.view, units);
      return { ok: true };
    } catch (error) {
      if (isBackendError(error) && error.status === 400) return { ok: false, error };
      if (!this.#host.isClosed()) this.#host.workspace.report('save', error);
      return { ok: false };
    } finally {
      this.#busyUnits.delete(unitId);
      this.#readOwed();
    }
  }

  setUnitPlannedDate(unitId: string, plannedDate: string | null): Promise<ScheduleWriteResult> {
    const { courseId, workspace } = this.#host;
    return this.#writeUnit(
      unitId,
      async (courses) => {
        const saved = await courses.putUnitSchedule(
          courseId,
          unitId,
          { plannedDate },
          workspace.info?.id,
        );
        return {
          row: (unit) => ({ ...unit, myPlannedDate: saved.plannedDate }),
          taken: () => {
            this.#host.applyProgress(saved);
          },
        };
      },
      () => this.#host.canTrack(),
    );
  }

  patchUnitMeta(
    unitId: string,
    patch: Pick<UnitPatch, 'amount' | 'amountUnit' | 'scheduledDate'>,
  ): Promise<ScheduleWriteResult> {
    return this.#writeUnit(
      unitId,
      async (courses) => {
        const updated = await courses.patchUnit(this.#host.courseId, unitId, patch);
        return {
          row: (unit) => ({
            ...unit,
            amount: updated.amount ?? null,
            amountUnit: updated.amountUnit ?? null,
            scheduledDate: updated.scheduledDate ?? null,
          }),
          taken: () => {
            this.#host.takeUnit(updated);
          },
        };
      },
      () => this.#host.canEdit(),
    );
  }
}
