/**
 * Cards that repeat (a card's `recurrence`): every `every` days, weeks,
 * months or years, counted from the due date (`due`) or from the day the
 * card is done (`done`), with optional `byWeekday` (for weekly rules),
 * inclusive `until` date, and completion `mode` (`spawn_next` default or
 * `advance_due`). Only a board with a rule of done and a date property lets
 * a card repeat.
 *
 * The dates mirror the server's (`crates/model/src/recurrence.rs`), which
 * the in-memory backend follows with these functions: a month on from the
 * 31st clamps to the last day of shorter months (Feb 28/29, Apr 30), and
 * each step is counted from the first date (`from`) so month-ends and leap
 * days stay anchored across chains.
 */
import { wallTimeOf, instantOfWallTime, occurrenceOf } from './date-entry.ts';
import {
  addDays,
  calendarDate,
  dateOfInstant,
  daysBetween,
  parseCalendarDate,
  type CalendarDate,
} from './dates.ts';
import type { PropertyValue } from './wire-blocks.ts';
import type { Container, DoneRule, PropertyTemplate, StoredDateValue } from './wire.ts';

export type RecurrenceUnit = 'day' | 'week' | 'month' | 'year';
export type RecurrenceAnchor = 'due' | 'done';
export type RecurrenceWeekday = 'mon' | 'tue' | 'wed' | 'thu' | 'fri' | 'sat' | 'sun';
export type RecurrenceMode = 'spawn_next' | 'advance_due';

export interface Recurrence {
  /** How many units apart: from 1 to `MOST_PERIODS`. */
  every: number;
  unit: RecurrenceUnit;
  anchor: RecurrenceAnchor;
  /**
   * The due date of the first card of the chain, which the steps are counted
   * from: the server's, handed to each next card and taken away when how the
   * card repeats or its due date is changed. None for the first card.
   */
  from?: CalendarDate;
  /** Optional weekdays (`mon`..`sun`) for weekly rules (`unit === 'week'` only). */
  byWeekday?: RecurrenceWeekday[];
  /** Optional inclusive end date (`YYYY-MM-DD`) after which the series stops. */
  until?: CalendarDate;
  /** What completing a card does (`spawn_next` default, or `advance_due`). */
  mode?: RecurrenceMode;
}

/** The most units one step may span. */
export const MOST_PERIODS = 365;

export const RECURRENCE_UNITS: readonly RecurrenceUnit[] = ['day', 'week', 'month', 'year'];

export const RECURRENCE_WEEKDAYS: readonly RecurrenceWeekday[] = [
  'mon',
  'tue',
  'wed',
  'thu',
  'fri',
  'sat',
  'sun',
];

export const RECURRENCE_MODES: readonly RecurrenceMode[] = ['spawn_next', 'advance_due'];

function weekdayRank(day: RecurrenceWeekday): number {
  return RECURRENCE_WEEKDAYS.indexOf(day);
}

function normalizeWeekdays(
  unit: RecurrenceUnit,
  days: readonly RecurrenceWeekday[] | undefined,
): RecurrenceWeekday[] | undefined {
  if (unit !== 'week' || !days || days.length === 0) return undefined;
  const unique = [...new Set(days)].sort((a, b) => weekdayRank(a) - weekdayRank(b));
  return unique.length > 0 ? unique : undefined;
}

/** Effective completion mode of a recurrence rule (`spawn_next` when omitted). */
export function modeOf(recurrence: Recurrence): RecurrenceMode {
  return recurrence.mode ?? 'spawn_next';
}

/** A recurrence as a card's fields hold it; undefined for anything else. */
export function readRecurrence(value: unknown): Recurrence | undefined {
  if (typeof value !== 'object' || value === null) return undefined;
  const { every, unit, anchor, from, byWeekday, until, mode } = value as Record<string, unknown>;
  if (typeof every !== 'number' || !Number.isInteger(every)) return undefined;
  if (every < 1 || every > MOST_PERIODS) return undefined;
  if (!RECURRENCE_UNITS.includes(unit as RecurrenceUnit)) return undefined;
  if (anchor !== 'due' && anchor !== 'done') return undefined;
  const parsedUnit = unit as RecurrenceUnit;
  const first = typeof from === 'string' ? parseCalendarDate(from) : undefined;
  if (from !== undefined && !first) return undefined;
  const parsedUntil = typeof until === 'string' ? parseCalendarDate(until) : undefined;
  if (until !== undefined && !parsedUntil) return undefined;
  if (first && parsedUntil && parsedUntil < first) return undefined;
  const parsedWeekdays = parseWeekdays(parsedUnit, byWeekday);
  if (parsedWeekdays === null) return undefined;
  if (mode !== undefined && mode !== 'spawn_next' && mode !== 'advance_due') return undefined;
  return {
    every,
    unit: parsedUnit,
    anchor,
    ...(first ? { from: first } : {}),
    ...(parsedWeekdays ? { byWeekday: parsedWeekdays } : {}),
    ...(parsedUntil ? { until: parsedUntil } : {}),
    ...(mode === 'advance_due' ? { mode } : {}),
  };
}

function parseWeekdays(unit: RecurrenceUnit, raw: unknown): RecurrenceWeekday[] | undefined | null {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw)) return null;
  if (raw.length === 0) return undefined;
  if (unit !== 'week') return null;
  const seen = new Set<RecurrenceWeekday>();
  for (const item of raw) {
    if (typeof item !== 'string' || !RECURRENCE_WEEKDAYS.includes(item as RecurrenceWeekday)) {
      return null;
    }
    const day = item as RecurrenceWeekday;
    if (seen.has(day)) return null;
    seen.add(day);
  }
  return [...seen].sort((a, b) => weekdayRank(a) - weekdayRank(b));
}

/** The same rule, as the first card of a chain has it (without `from`, normalized). */
export function anew(recurrence: Recurrence): Recurrence {
  const byWeekday = normalizeWeekdays(recurrence.unit, recurrence.byWeekday);
  return {
    every: recurrence.every,
    unit: recurrence.unit,
    anchor: recurrence.anchor,
    ...(byWeekday ? { byWeekday } : {}),
    ...(recurrence.until ? { until: recurrence.until } : {}),
    ...(recurrence.mode === 'advance_due' ? { mode: recurrence.mode } : {}),
  };
}

function sameWeekdays(
  a: readonly RecurrenceWeekday[] | undefined,
  b: readonly RecurrenceWeekday[] | undefined,
): boolean {
  const left = a ?? [];
  const right = b ?? [];
  return left.length === right.length && left.every((day, idx) => day === right[idx]);
}

/** Whether both rules have the same cadence (ignoring `from`, `until`, and `mode`). */
export function sameRhythm(first?: Recurrence, second?: Recurrence): boolean {
  if (!first || !second) return first === second;
  return (
    first.every === second.every &&
    first.unit === second.unit &&
    first.anchor === second.anchor &&
    sameWeekdays(
      normalizeWeekdays(first.unit, first.byWeekday),
      normalizeWeekdays(second.unit, second.byWeekday),
    )
  );
}

/** Whether both repeat alike, wherever their chains are counted from. */
export function sameRecurrence(first?: Recurrence, second?: Recurrence): boolean {
  if (!first || !second) return first === second;
  return (
    sameRhythm(first, second) && first.until === second.until && modeOf(first) === modeOf(second)
  );
}

/** What the due date editor offers: none, presets, or a custom interval/anchor. */
export type RecurrenceChoice =
  'none' | 'daily' | 'weekly' | 'biweekly' | 'monthly' | 'yearly' | 'custom';

export const RECURRENCE_CHOICES: readonly RecurrenceChoice[] = [
  'none',
  'daily',
  'weekly',
  'biweekly',
  'monthly',
  'yearly',
  'custom',
];

const PRESETS: Record<Exclude<RecurrenceChoice, 'none' | 'biweekly' | 'custom'>, RecurrenceUnit> = {
  daily: 'day',
  weekly: 'week',
  monthly: 'month',
  yearly: 'year',
};

/** The choice a recurrence is: a standard due-anchored preset, or custom. */
export function choiceOf(recurrence: Recurrence | undefined): RecurrenceChoice {
  if (!recurrence) return 'none';
  if (recurrence.anchor !== 'due') return 'custom';
  if (recurrence.unit === 'week' && recurrence.every === 2) return 'biweekly';
  if (recurrence.every !== 1) return 'custom';
  const preset = Object.entries(PRESETS).find(([, unit]) => unit === recurrence.unit);
  return (preset?.[0] as RecurrenceChoice | undefined) ?? 'custom';
}

/** The recurrence a choice makes; `custom` keeps the current one or starts every 2 weeks. */
export function recurrenceOfChoice(
  choice: RecurrenceChoice,
  current?: Recurrence,
): Recurrence | undefined {
  if (choice === 'none') return undefined;
  if (choice === 'custom') return current ?? { every: 2, unit: 'week', anchor: 'due' };
  const shared = {
    ...(current?.until ? { until: current.until } : {}),
    ...(current?.mode === 'advance_due' ? { mode: current.mode } : {}),
  };
  if (choice === 'biweekly') {
    const byWeekday = normalizeWeekdays('week', current?.byWeekday);
    return {
      every: 2,
      unit: 'week',
      anchor: 'due',
      ...(byWeekday ? { byWeekday } : {}),
      ...shared,
    };
  }
  const unit = PRESETS[choice];
  const byWeekday = unit === 'week' ? normalizeWeekdays('week', current?.byWeekday) : undefined;
  return { every: 1, unit, anchor: 'due', ...(byWeekday ? { byWeekday } : {}), ...shared };
}

/** The date property a board's cards are due by: the one it names, or its first. */
export function duePropertyOf(board: Container): PropertyTemplate | undefined {
  const dates = board.cardProperties.filter((prop) => prop.type === 'date' && prop.id !== '');
  return dates.find((prop) => prop.id === board.dueDatePropertyId) ?? dates[0];
}

/**
 * Whether a card of `board` may repeat: it has a rule of done of a property
 * it has, and names one of its date properties as its due date (the first
 * one it falls back to without a name is not enough).
 */
export function boardLetsCardsRepeat(board: Container): boolean {
  const rule = board.doneWhen;
  return (
    board.cardProperties.some(
      (prop) => prop.type === 'date' && prop.id !== '' && prop.id === board.dueDatePropertyId,
    ) &&
    rule !== null &&
    rule !== undefined &&
    board.cardProperties.some((prop) => prop.id === rule.propertyId)
  );
}

/** Whether `value` of the rule's property makes a card done. */
export function isDoneValue(rule: DoneRule, value: PropertyValue | undefined): boolean {
  if (rule.kind === 'checkbox') return value === 'true';
  const ids = Array.isArray(value) ? value : typeof value === 'string' ? [value] : [];
  return ids.some((id) => typeof id === 'string' && rule.optionIds.includes(id));
}

/**
 * The value of the rule's property the next card starts with, not done, from
 * the completed card's (`current`) and the one it had before it was done
 * (`before`): of a choice of one, the option it was in if that is one and not
 * done, else the first that is not done; of several, those chosen but the
 * done ones; of a checkbox, none.
 */
export function notDoneValue(
  property: PropertyTemplate,
  rule: DoneRule,
  current: PropertyValue | undefined,
  before?: PropertyValue,
): PropertyValue | undefined {
  const done = (id: string): boolean => rule.kind === 'option' && rule.optionIds.includes(id);
  if (property.type === 'select') {
    const was = property.options.find((opt) => opt.id === before && !done(opt.id));
    return (was ?? property.options.find((opt) => !done(opt.id)))?.id;
  }
  if (property.type === 'multiSelect') {
    const kept = (Array.isArray(current) ? current : []).filter(
      (id): id is string => typeof id === 'string' && !done(id),
    );
    return kept.length > 0 ? kept : undefined;
  }
  if (property.type === 'checkbox') return undefined;
  return current;
}

const MONTH_DAYS = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

function daysInMonth(year: number, month: number): number {
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  return month === 2 && leap ? 29 : (MONTH_DAYS[month - 1] ?? 31);
}

/** Whether `date` falls on the last day of its calendar month (e.g. Jan 31, Feb 28/29, Apr 30). */
export function isMonthEnd(date: CalendarDate): boolean {
  const year = Number(date.slice(0, 4));
  const month = Number(date.slice(5, 7));
  const day = Number(date.slice(8, 10));
  return day === daysInMonth(year, month);
}

/** Zero-based Monday-first weekday index (0 = Mon .. 6 = Sun) of a calendar date. */
function weekdayIndex(date: CalendarDate): number {
  const utc = new Date(0);
  utc.setUTCFullYear(
    Number(date.slice(0, 4)),
    Number(date.slice(5, 7)) - 1,
    Number(date.slice(8, 10)),
  );
  return (utc.getUTCDay() + 6) % 7;
}

/** First date strictly after `after` matching `weekdays` in an `every`-week cycle from `anchor`. */
function firstAfterByWeekday(
  anchor: CalendarDate,
  after: CalendarDate,
  every: number,
  weekdays: readonly RecurrenceWeekday[],
): CalendarDate | undefined {
  const sorted = normalizeWeekdays('week', weekdays);
  if (!sorted) return undefined;
  const anchorMon = addDays(anchor, -weekdayIndex(anchor));
  const afterNext = addDays(after, 1);
  const afterMon = addDays(afterNext, -weekdayIndex(afterNext));
  const weeksSince = Math.trunc(daysBetween(anchorMon, afterMon) / 7);
  const baseK = weeksSince <= 0 ? 0 : Math.ceil(weeksSince / every);
  for (let delta = 0; delta < 2; delta += 1) {
    const weekMon = parseCalendarDate(addDays(anchorMon, (baseK + delta) * every * 7));
    if (!weekMon) return undefined;
    for (const wd of sorted) {
      const candidate = parseCalendarDate(addDays(weekMon, weekdayRank(wd)));
      if (candidate && candidate > after) return candidate;
    }
  }
  return undefined;
}

/** `count` steps of the recurrence after `date`; undefined past the year 9999. */
function stepsAfter(
  date: CalendarDate,
  recurrence: Recurrence,
  count: number,
): CalendarDate | undefined {
  const units = recurrence.every * count;
  if (recurrence.unit === 'day' || recurrence.unit === 'week') {
    const moved = addDays(date, recurrence.unit === 'day' ? units : units * 7);
    return parseCalendarDate(moved);
  }
  const months = recurrence.unit === 'month' ? units : units * 12;
  const total = Number(date.slice(0, 4)) * 12 + Number(date.slice(5, 7)) - 1 + months;
  const year = Math.floor(total / 12);
  const month = (total % 12) + 1;
  if (year > 9999) return undefined;
  const day = Math.min(Number(date.slice(8, 10)), daysInMonth(year, month));
  return calendarDate(year, month, day);
}

/** Whole units from `anchor` to `today`, at most as many as there are. */
function unitsBetween(anchor: CalendarDate, today: CalendarDate, unit: RecurrenceUnit): number {
  if (unit === 'day') return daysBetween(anchor, today);
  if (unit === 'week') return Math.trunc(daysBetween(anchor, today) / 7);
  const part = (date: CalendarDate, from: number, to: number): number =>
    Number(date.slice(from, to));
  const months =
    (part(today, 0, 4) - part(anchor, 0, 4)) * 12 +
    (part(today, 5, 7) - part(anchor, 5, 7)) -
    (part(today, 8, 10) < part(anchor, 8, 10) ? 1 : 0);
  return unit === 'month' ? months : Math.trunc(months / 12);
}

/** The first date after `today` a whole number of steps (one at least) after `anchor`. */
function firstAfter(
  recurrence: Recurrence,
  anchor: CalendarDate,
  today: CalendarDate,
): CalendarDate | undefined {
  const whole = unitsBetween(anchor, today, recurrence.unit);
  let count = Math.max(1, Math.trunc(whole / recurrence.every) - 1);
  for (let tries = 0; tries < 4; tries += 1) {
    const date = stepsAfter(anchor, recurrence, count);
    if (date === undefined) return undefined;
    if (date > today) return date;
    count += 1;
  }
  return undefined;
}

function storedDue(due: PropertyValue | undefined): Partial<StoredDateValue> {
  return typeof due === 'object' && !Array.isArray(due) ? due : {};
}

/** The day a due value begins on in `timeZone`: its first date, or the day of its time. */
export function dueDateOf(
  due: PropertyValue | undefined,
  timeZone: string,
): CalendarDate | undefined {
  const { from } = storedDue(due);
  if (typeof from === 'string') return parseCalendarDate(from);
  return typeof from === 'number' ? wallTimeOf(from, timeZone).date : undefined;
}

/** What the steps after a card due `old` count from: its chain's first, unless that is after it. */
function originOf(recurrence: Recurrence, old: CalendarDate): CalendarDate {
  return recurrence.from !== undefined && recurrence.from <= old ? recurrence.from : old;
}

/**
 * How the next card repeats, after a card due `due` (in `timeZone`'s days),
 * as the server hands it on: counted from the due date, from the first date
 * of the chain, `due`'s own for its first card; from the day it is done, from
 * nothing.
 */
export function handedOn(
  recurrence: Recurrence,
  due: PropertyValue | undefined,
  timeZone: string,
): Recurrence {
  const base = anew(recurrence);
  const old = recurrence.anchor === 'due' ? dueDateOf(due, timeZone) : undefined;
  const origin = old ? originOf(recurrence, old) : undefined;
  const keepOrigin = origin && (!base.until || origin <= base.until) ? origin : undefined;
  return { ...base, ...(keepOrigin ? { from: keepOrigin } : {}) };
}

function nextOccurrenceDate(
  recurrence: Recurrence,
  old: CalendarDate | undefined,
  today: CalendarDate,
): CalendarDate | undefined {
  const weekdays = normalizeWeekdays(recurrence.unit, recurrence.byWeekday);
  let next: CalendarDate | undefined;
  if (old !== undefined && recurrence.anchor === 'due') {
    const origin = originOf(recurrence, old);
    const floor = today > old ? today : old;
    next = weekdays
      ? firstAfterByWeekday(origin, floor, recurrence.every, weekdays)
      : firstAfter(recurrence, origin, floor);
  } else {
    next = weekdays
      ? firstAfterByWeekday(today, today, recurrence.every, weekdays)
      : stepsAfter(today, recurrence, 1);
  }
  if (!next) return undefined;
  if (recurrence.until !== undefined && next > recurrence.until) return undefined;
  return next;
}

/**
 * The due value of the next occurrence, as the server gives it: of the kind
 * the completed card's is (a date, a range, a time), moved on as the rule
 * says; a range keeps its length, a time its time of day in `timeZone`.
 * Returns `undefined` when `until` would be exceeded or past the year 9999.
 */
export function nextDueValue(
  recurrence: Recurrence,
  due: PropertyValue | undefined,
  now: number,
  timeZone: string,
): StoredDateValue | undefined {
  const today = dateOfInstant(now, timeZone);
  const stored = storedDue(due);
  if (typeof stored.from === 'string') {
    const old = parseCalendarDate(stored.from);
    const next = old ? nextOccurrenceDate(recurrence, old, today) : undefined;
    if (!old || !next) return undefined;
    if (typeof stored.to !== 'string') return { from: next };
    const end = parseCalendarDate(stored.to);
    const moved = end && parseCalendarDate(addDays(end, daysBetween(old, next)));
    return moved ? { from: next, to: moved } : undefined;
  }
  if (typeof stored.from === 'number') {
    const wall = wallTimeOf(stored.from, timeZone);
    const next = nextOccurrenceDate(recurrence, wall.date, today);
    if (!next) return undefined;
    // The clocks read to the minute; the seconds of the time stay as they were.
    const seconds = ((stored.from % 60_000) + 60_000) % 60_000;
    const from =
      instantOfWallTime({ ...wall, date: next }, timeZone, occurrenceOf(stored.from, timeZone)) +
      seconds;
    if (typeof stored.to !== 'number') return { from };
    return { from, to: stored.to + (from - stored.from) };
  }
  const first = nextOccurrenceDate(recurrence, undefined, today);
  return first ? { from: first } : undefined;
}
