/**
 * The baseline of a chart: the days its cards were on when the reader took it,
 * and how far each has slipped since.
 *
 * It holds the identifiers of cards and their days, nothing of what they say.
 * It is of one date property: a chart placed by another has none. Where it is
 * kept is not known here (features/views/gantt/plan.svelte.ts).
 */
import { daysBetween, parseCalendarDate, type CalendarDate } from './dates.ts';
import type { Days } from './dependencies.ts';
import type { PlannedBar } from './gantt-critical-path.ts';

export interface Baseline {
  /** The reader's day it was taken on. */
  takenOn: CalendarDate;
  /** The date property the cards were placed by; empty: by when they were made. */
  property: string;
  days: ReadonlyMap<string, Days>;
}

/** The shape of what is stored: one of another number is not read. */
const VERSION = 1;
/** The most cards a device keeps of one baseline, some 140 kB: a device has 5 MB for all of fvoci. */
export const MOST_STORED = 2000;

export function takeBaseline(
  bars: Iterable<PlannedBar>,
  property: string,
  takenOn: CalendarDate,
): Baseline {
  const days = new Map([...bars].map(({ id, first, last }) => [id, { first, last }]));
  return { takenOn, property, days };
}

/**
 * A baseline as a device keeps it: plain JSON, each card with its first and its
 * last day. None of a board with more cards than a device is to keep.
 */
export function storedBaseline({ takenOn, property, days }: Baseline): object | undefined {
  if (days.size > MOST_STORED) return undefined;
  const cards = Object.fromEntries([...days].map(([id, { first, last }]) => [id, [first, last]]));
  return { version: VERSION, takenOn, property, cards };
}

const dateOf = (value: unknown): CalendarDate | undefined =>
  typeof value === 'string' ? parseCalendarDate(value) : undefined;

function daysOf(value: unknown): Days | undefined {
  if (!Array.isArray(value) || value.length !== 2) return undefined;
  const [first, last] = value.map(dateOf);
  return first && last && first <= last ? { first, last } : undefined;
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/**
 * The baseline a device kept, read from its parsed JSON: undefined for what is
 * none, or is one of a shape this version does not know. A card whose days are
 * no days is left out, and the others stay.
 */
export function parseBaseline(stored: unknown): Baseline | undefined {
  if (!isRecord(stored) || stored.version !== VERSION || !isRecord(stored.cards)) return undefined;
  const takenOn = dateOf(stored.takenOn);
  const { property } = stored;
  if (!takenOn || typeof property !== 'string') return undefined;
  const days = new Map<string, Days>();
  for (const [id, value] of Object.entries(stored.cards)) {
    const read = daysOf(value);
    if (read) days.set(id, read);
  }
  return { takenOn, property, days };
}

/** A card of the baseline against where it is now. */
export interface Slip {
  /** Its days in the baseline. */
  was: Days;
  /** How many days later it ends; below nothing: earlier. */
  days: number;
  /** Whether either of its ends moved. */
  moved: boolean;
}

/** The slip of each of `bars` the baseline knows. A card dated since has none; no baseline, none has. */
export function slipsOf(
  baseline: Baseline | undefined,
  bars: Iterable<PlannedBar>,
): Map<string, Slip> {
  const slips = new Map<string, Slip>();
  for (const { id, first, last } of bars) {
    const was = baseline?.days.get(id);
    if (!was) continue;
    const moved = was.first !== first || was.last !== last;
    slips.set(id, { was, days: daysBetween(was.last, last), moved });
  }
  return slips;
}

export interface SlipSummary {
  /** How many cards end later than in the baseline, and by how many days the worst of them. */
  late: number;
  mostLate: number;
  /** The same of those that end earlier. */
  early: number;
  mostEarly: number;
}

export function slipSummary(slips: Iterable<Slip>): SlipSummary {
  const summary = { late: 0, mostLate: 0, early: 0, mostEarly: 0 };
  for (const { days } of slips) {
    if (days > 0) summary.late += 1;
    if (days < 0) summary.early += 1;
    summary.mostLate = Math.max(summary.mostLate, days);
    summary.mostEarly = Math.max(summary.mostEarly, -days);
  }
  return summary;
}

/** The days each moved card was on: the chart shows them too, where it has room. */
export function movedFrom(slips: Iterable<Slip>): Days[] {
  return [...slips].flatMap(({ was, moved }) => (moved ? [was] : []));
}
