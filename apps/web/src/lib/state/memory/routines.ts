/**
 * The routines of a workspace in memory, as the server has them
 * (`crates/server/src/app/routines.rs`): a member who is no guest reads and
 * writes them, each one's days are theirs, the maker, an admin or the owner
 * of the space changes a routine, a day is today or one of the 13 before it,
 * a habit's day is 0 or 1, and the shared workspace alone has a team (counts
 * and values, never notes).
 */
import { addDays, dateOfInstant, daysBetween, type CalendarDate } from '../../logic/dates.ts';
import { isTimeZone } from '../../logic/regional.ts';
import { BACKFILL_DAYS, isDate, isDone, mondayOf, weeklyStreak } from '../../logic/routine-days.ts';
import type {
  CreateRoutineRequest,
  PatchRoutineRequest,
  PutRoutineLogRequest,
  RoutineList,
  RoutineLog,
  RoutineParticipants,
  RoutinesApi,
  RoutineView,
  TodayRoutines,
} from '../routine-types.ts';
import { effectiveTimeZone } from '../schedule-day.svelte.ts';

import { settingsOf } from './account.ts';
import { fail } from './refuse.ts';
import { ownSpaceOf } from './spaces.ts';
import type { World } from './world.ts';

type Stored = Omit<
  RoutineView,
  | 'canEdit'
  | 'logs'
  | 'todayLog'
  | 'team'
  | 'currentWeeklyStreak'
  | 'bestWeeklyStreak'
  | 'thisWeekDone'
>;

interface Day extends RoutineLog {
  routineId: string;
  userId: string;
}

interface Kept {
  readonly routines: Map<string, Stored>;
  /** By `routineId userId date`. */
  readonly days: Map<string, Day>;
}

const KEPT = new WeakMap<World, Kept>();
const MAX_ACTIVE = 100;
const MAX_TOTAL = 500;
const TEAM_DAYS = 30;

/** A member of a change that the body names: neither left out nor `null`. */
function given<T>(value: T | null | undefined): value is T {
  return value !== undefined && value !== null;
}

function keptOf(world: World): Kept {
  let kept = KEPT.get(world);
  if (!kept) {
    kept = { routines: new Map(), days: new Map() };
    KEPT.set(world, kept);
  }
  return kept;
}

function text(
  raw: unknown,
  field: string,
  max: number,
  required: boolean,
  allowNewline = false,
): string {
  const value = typeof raw === 'string' ? raw.trim() : '';
  const badControl = allowNewline ? /(?!\n)\p{Cc}/u : /\p{Cc}/u;
  if ((required && !value) || Array.from(value).length > max || badControl.test(value)) {
    fail(400, `${field} is not allowed`, { field });
  }
  return value;
}

function target(raw: unknown): number {
  if (typeof raw !== 'number' || !Number.isFinite(raw) || raw <= 0 || raw > 1_000_000) {
    fail(400, 'targetValue is above 0 to 1000000', { field: 'targetValue' });
  }
  return raw;
}

function days(raw: unknown): number {
  if (typeof raw !== 'number' || !Number.isInteger(raw) || raw < 1 || raw > 7) {
    fail(400, 'targetDaysPerWeek is 1 to 7', { field: 'targetDaysPerWeek' });
  }
  return raw;
}

export class MemoryRoutines implements RoutinesApi {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
  }

  /** The workspace as the reader is in it: 404 for a guest or a space not theirs. */
  #enter(workspaceId: string): { shared: boolean; admin: boolean } {
    const world = this.#world;
    const own = ownSpaceOf(world, this.#userId);
    if (workspaceId === own.id) return { shared: false, admin: true };
    const member = world.workspaceMembers.size === 0 || world.workspaceMembers.has(this.#userId);
    if (workspaceId !== world.workspace.id || !member || world.workspaceGuests.has(this.#userId)) {
      fail(404, 'no such workspace');
    }
    return { shared: true, admin: world.workspace.role === 'admin' };
  }

  /** The day in the zone of the reader's setting, `auto` the device's, as the server has it. */
  #today(): CalendarDate {
    const zone = effectiveTimeZone(settingsOf(this.#world, this.#userId).timeZone);
    return dateOfInstant(this.#world.now(), isTimeZone(zone) ? zone : 'UTC');
  }

  #routine(workspaceId: string, routineId: string): Stored {
    const routine = keptOf(this.#world).routines.get(routineId);
    if (routine?.workspaceId !== workspaceId) fail(404, 'no such routine');
    return routine;
  }

  #daysOf(routineId: string, userId?: string): Day[] {
    return [...keptOf(this.#world).days.values()]
      .filter((day) => day.routineId === routineId && (!userId || day.userId === userId))
      .sort((a, b) => a.date.localeCompare(b.date));
  }

  #view(
    routine: Stored,
    place: { shared: boolean; admin: boolean },
    range: { from: string; to: string } | 'today',
  ): RoutineView {
    const today = this.#today();
    const mine = this.#daysOf(routine.id, this.#userId);
    const { kind, targetValue: goal } = routine;
    const archived = Boolean(routine.archivedAt);
    const streak = archived
      ? { current: 0, best: 0, thisWeekDone: 0 }
      : weeklyStreak(mine, today, kind, goal, routine.targetDaysPerWeek);
    const strip = (day: Day): RoutineLog => ({ date: day.date, value: day.value, note: day.note });
    const shown =
      range === 'today'
        ? mine.filter((day) => day.date === today)
        : mine.filter((day) => day.date >= range.from && day.date <= range.to);
    const todayDay = archived ? undefined : mine.find((day) => day.date === today);
    const view: RoutineView = {
      ...routine,
      canEdit: !place.shared || place.admin || routine.createdBy === this.#userId,
      logs: archived ? [] : shown.map(strip),
      currentWeeklyStreak: streak.current,
      bestWeeklyStreak: streak.best,
      thisWeekDone: streak.thisWeekDone,
    };
    if (todayDay) view.todayLog = strip(todayDay);
    if (place.shared) {
      if (archived) {
        view.team = { participants: 0, checkedInToday: 0 };
      } else {
        const since = addDays(today, -(TEAM_DAYS - 1));
        const recent = this.#daysOf(routine.id).filter(
          (day) =>
            day.date >= since && day.date <= today && !this.#world.workspaceGuests.has(day.userId),
        );
        const doneToday = recent.filter(
          (day) => day.date === today && isDone(kind, goal, day.value),
        );
        view.team = {
          participants: new Set(recent.map((day) => day.userId)).size,
          checkedInToday: new Set(doneToday.map((day) => day.userId)).size,
        };
      }
    }
    return view;
  }

  #ordered(workspaceId: string): Stored[] {
    return [...keptOf(this.#world).routines.values()]
      .filter((one) => one.workspaceId === workspaceId)
      .sort(
        (a, b) =>
          Number(Boolean(a.archivedAt)) - Number(Boolean(b.archivedAt)) ||
          a.sortOrder - b.sortOrder ||
          a.createdAt - b.createdAt,
      );
  }

  #checkCaps(workspaceId: string, adding: 'active' | 'any'): void {
    const all = this.#ordered(workspaceId);
    const active = all.filter((one) => !one.archivedAt).length;
    if (active >= MAX_ACTIVE || (adding === 'any' && all.length >= MAX_TOTAL)) {
      fail(400, 'too many routines in the workspace', { field: 'routines' });
    }
  }

  async list(workspaceId: string, range?: { from: string; to: string }): Promise<RoutineList> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    const today = this.#today();
    const weekStart = mondayOf(today);
    const span = range ?? { from: addDays(weekStart as CalendarDate, -7 * 52), to: today };
    if (!isDate(span.from) || !isDate(span.to)) {
      fail(400, 'from and to must be YYYY-MM-DD dates', { field: 'from' });
    }
    const length = daysBetween(span.from as CalendarDate, span.to as CalendarDate);
    if (!(length >= 0 && length < 371)) fail(400, 'from..to is 0 to 370 days', { field: 'from' });
    return {
      today,
      weekStart,
      ...span,
      shared: place.shared,
      routines: this.#ordered(workspaceId).map((one) => this.#view(one, place, span)),
    };
  }

  async today(workspaceId: string): Promise<TodayRoutines> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    const routines = this.#ordered(workspaceId)
      .filter((one) => !one.archivedAt)
      .map((one) => {
        const view = this.#view(one, { ...place, shared: false }, 'today');
        return {
          id: view.id,
          title: view.title,
          icon: view.icon,
          color: view.color,
          kind: view.kind,
          unit: view.unit,
          targetValue: view.targetValue,
          targetDaysPerWeek: view.targetDaysPerWeek,
          todayValue: view.todayLog?.value ?? 0,
          thisWeekDone: view.thisWeekDone,
          currentWeeklyStreak: view.currentWeeklyStreak,
        };
      });
    return { today: this.#today(), routines };
  }

  async create(workspaceId: string, request: CreateRoutineRequest): Promise<RoutineView> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    const kind = request.kind;
    const unit = text(request.unit ?? '', 'unit', 24, false);
    const goal = kind === 'check' ? 1 : target(request.targetValue ?? 1);
    if (kind === 'check' && (unit || (request.targetValue ?? 1) !== 1)) {
      fail(400, 'a habit has no unit and a target of 1', { field: 'unit' });
    }
    this.#checkCaps(workspaceId, 'any');
    const now = this.#world.now();
    const all = this.#ordered(workspaceId);
    const routine: Stored = {
      id: this.#world.newId(),
      workspaceId,
      createdBy: this.#userId,
      title: text(request.title, 'title', 80, true),
      icon: text(request.icon ?? '', 'icon', 16, false),
      color: request.color ?? 'green',
      kind,
      unit,
      targetValue: goal,
      targetDaysPerWeek: days(request.targetDaysPerWeek ?? 5),
      sortOrder: all.length
        ? Math.min(2_147_483_647, Math.max(...all.map((one) => one.sortOrder)) + 1)
        : 0,
      createdAt: now,
      updatedAt: now,
    };
    keptOf(this.#world).routines.set(routine.id, routine);
    return this.#view(routine, place, 'today');
  }

  async patch(
    workspaceId: string,
    routineId: string,
    request: PatchRoutineRequest,
  ): Promise<RoutineView> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    const routine = this.#routine(workspaceId, routineId);
    if (!this.#view(routine, place, 'today').canEdit) fail(403, 'not yours to change');
    const next: Stored = { ...routine, updatedAt: this.#world.now() };
    const { title, icon, color, unit, targetValue, targetDaysPerWeek, sortOrder } = request;
    if (given(title)) next.title = text(title, 'title', 80, true);
    if (given(icon)) next.icon = text(icon, 'icon', 16, false);
    if (given(color)) next.color = color;
    if (given(unit)) next.unit = text(unit, 'unit', 24, false);
    if (given(targetValue)) next.targetValue = target(targetValue);
    if (given(targetDaysPerWeek)) next.targetDaysPerWeek = days(targetDaysPerWeek);
    if (given(sortOrder)) next.sortOrder = sortOrder;
    if (next.kind === 'check' && (next.unit || next.targetValue !== 1)) {
      fail(400, 'a habit has no unit and a target of 1', { field: 'unit' });
    }
    if (request.archived === true && !routine.archivedAt) next.archivedAt = next.updatedAt;
    if (request.archived === false && routine.archivedAt) {
      this.#checkCaps(workspaceId, 'active');
      delete next.archivedAt;
    }
    keptOf(this.#world).routines.set(routineId, next);
    return this.#view(next, place, 'today');
  }

  async remove(workspaceId: string, routineId: string): Promise<void> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    const routine = this.#routine(workspaceId, routineId);
    if (!this.#view(routine, place, 'today').canEdit) fail(403, 'not yours to take away');
    const kept = keptOf(this.#world);
    kept.routines.delete(routineId);
    for (const [key, day] of kept.days) if (day.routineId === routineId) kept.days.delete(key);
  }

  async putLog(
    workspaceId: string,
    routineId: string,
    date: string,
    request: PutRoutineLogRequest,
  ): Promise<RoutineView> {
    await this.#gate();
    return this.#write(workspaceId, routineId, date, request);
  }

  async deleteLog(workspaceId: string, routineId: string, date: string): Promise<RoutineView> {
    await this.#gate();
    return this.#write(workspaceId, routineId, date, undefined);
  }

  #write(
    workspaceId: string,
    routineId: string,
    date: string,
    request: PutRoutineLogRequest | undefined,
  ): RoutineView {
    const place = this.#enter(workspaceId);
    const routine = this.#routine(workspaceId, routineId);
    if (routine.archivedAt) fail(404, 'no such routine');
    const back = daysBetween(date as CalendarDate, this.#today());
    if (!isDate(date) || !(back >= 0 && back < BACKFILL_DAYS)) {
      fail(400, 'logDate is today or one of the 13 days before it', { field: 'logDate' });
    }
    const value = request?.value ?? 0;
    const bad = !Number.isFinite(value) || value < 0 || value > 1_000_000;
    if (bad || (routine.kind === 'check' && value !== 0 && value !== 1)) {
      fail(400, 'value is not allowed', { field: 'value' });
    }
    const key = `${routineId} ${this.#userId} ${date}`;
    const kept = keptOf(this.#world);
    const existing = kept.days.get(key);
    const note = given(request?.note)
      ? text(request.note, 'note', 280, false, true)
      : (existing?.note ?? '');
    if (value === 0) kept.days.delete(key);
    else kept.days.set(key, { routineId, userId: this.#userId, date, value, note });
    const view = this.#view(routine, place, { from: date, to: date });
    return view;
  }

  async participants(workspaceId: string, routineId: string): Promise<RoutineParticipants> {
    await this.#gate();
    const place = this.#enter(workspaceId);
    if (!place.shared) fail(404, 'no team in an own space');
    const routine = this.#routine(workspaceId, routineId);
    if (routine.archivedAt) fail(404, 'no such routine');
    const today = this.#today();
    const from = addDays(today, -(TEAM_DAYS - 1));
    const monday = mondayOf(today);
    const byUser = new Map<string, Day[]>();
    for (const day of this.#daysOf(routineId)) {
      if (day.date < from || day.date > today || this.#world.workspaceGuests.has(day.userId)) {
        continue;
      }
      byUser.set(day.userId, [...(byUser.get(day.userId) ?? []), day]);
    }
    const done = (day: Day) => isDone(routine.kind, routine.targetValue, day.value);
    const participants = [...byUser]
      .map(([userId, rows]) => ({
        userId,
        thisWeekDone: rows.filter((day) => day.date >= monday && done(day)).length,
        checkedInToday: rows.some((day) => day.date === today && done(day)),
        days: rows.map((day) => ({ date: day.date, value: day.value })),
      }))
      .sort((a, b) => (b.days.at(-1)?.date ?? '').localeCompare(a.days.at(-1)?.date ?? ''));
    return { today, from, participants: participants.slice(0, 200) };
  }
}
