/**
 * How a goal keeps pace with its own days, and where its check-ins say it is going. The state
 * comes of what a row of the list has alone (its days and its progress), so that the strip, a
 * card and the goal opened always say the same. The rates come of the check-ins, which only
 * the goal opened has. Days are the reader's (`today`, `timeZone`), never the device's.
 */
import {
  addDays,
  dateOfInstant,
  daysBetween,
  parseCalendarDate,
  type CalendarDate,
} from './dates.ts';
import type { Goal, GoalProgressPoint, GoalView } from './goal-wire.ts';

export const PACE_STATES = ['on_track', 'at_risk', 'behind', 'completed', 'no_window'] as const;
export type PaceState = (typeof PACE_STATES)[number];

/** The day it is for the reader, and the clock it is so on. */
export interface ReaderDay {
  readonly today: CalendarDate;
  readonly timeZone: string;
}

/** How many points its progress may be short of its days gone by, before it is at risk and behind. */
const ON_TRACK_WITHIN = 10;
const AT_RISK_WITHIN = 25;
/** How far back check-ins tell the rate a goal moves at now. */
const RECENT_DAYS = 42;
/** Check-ins closer together than this tell no weekly rate. */
const RATE_SPAN_DAYS = 4;
/** A forecast further away than this says no more than that the goal hardly moves. */
const FORECAST_DAYS = 3650;

export interface GoalWindow {
  readonly due: CalendarDate;
  /** How much of its days had gone by as today began, in percent. */
  readonly elapsed: number;
  /** The days until it is over, today and the due day among them; 0 once it is past due. */
  readonly daysLeft: number;
}

export interface GoalPace {
  readonly state: PaceState;
  /** In percent. */
  readonly progress: number;
  /** Undefined for a goal without both of its days, or with the due day before the start. */
  readonly window: GoalWindow | undefined;
}

export interface GoalForecast {
  /** Points of progress a week by its recent check-ins; undefined where they tell none. */
  readonly velocity: number | undefined;
  /** Points a week it takes from today to be done by the due day; undefined without days left. */
  readonly required: number | undefined;
  /** The day it is done at `velocity`; undefined where it does not get there. */
  readonly finish: CalendarDate | undefined;
}

const clamp = (value: number, low: number, high: number): number =>
  Math.min(high, Math.max(low, value));

function windowOf({ startDate, dueDate }: Goal, today: CalendarDate): GoalWindow | undefined {
  const start = parseCalendarDate(startDate ?? '');
  const due = parseCalendarDate(dueDate ?? '');
  if (!start || !due || due < start) return undefined;
  const days = daysBetween(start, due) + 1;
  const gone = clamp(daysBetween(start, today), 0, days);
  return {
    due,
    elapsed: (gone / days) * 100,
    daysLeft: Math.max(0, daysBetween(today, due) + 1),
  };
}

function stateOf(progress: number, window: GoalWindow | undefined): PaceState {
  if (progress >= 100) return 'completed';
  if (!window) return 'no_window';
  const short = window.elapsed - progress;
  if (window.daysLeft === 0 || short > AT_RISK_WITHIN) return 'behind';
  return short > ON_TRACK_WITHIN ? 'at_risk' : 'on_track';
}

/** The pace of a goal on `today`; undefined for one that is archived or dropped, and has none. */
export function paceOf(view: GoalView, today: CalendarDate): GoalPace | undefined {
  const { goal } = view;
  if (goal.archivedAt !== null || goal.status === 'dropped') return undefined;
  const progress = Number.isFinite(view.progressPercent) ? clamp(view.progressPercent, 0, 100) : 0;
  const window = windowOf(goal, today);
  const state = goal.status === 'achieved' ? 'completed' : stateOf(progress, window);
  return { state, progress, window };
}

/** How many of `paces` are in each state. */
export function paceCounts(paces: Iterable<GoalPace>): Record<PaceState, number> {
  const counts = { on_track: 0, at_risk: 0, behind: 0, completed: 0, no_window: 0 };
  for (const { state } of paces) counts[state] += 1;
  return counts;
}

/** Points a week between the first and the last of the recent check-ins of `history` (oldest first). */
function velocityOf(
  history: readonly GoalProgressPoint[],
  { today, timeZone }: ReaderDay,
): number | undefined {
  const since = addDays(today, -RECENT_DAYS);
  const recent = history
    .map(({ postedAt, progressPercent }) => ({
      day: dateOfInstant(postedAt, timeZone),
      progressPercent,
    }))
    .filter(({ day }) => day >= since);
  const first = recent[0];
  const last = recent.at(-1);
  if (!first || !last) return undefined;
  const days = daysBetween(first.day, last.day);
  if (days < RATE_SPAN_DAYS) return undefined;
  return ((last.progressPercent - first.progressPercent) / days) * 7;
}

export function forecastOf(
  { progress, window }: GoalPace,
  history: readonly GoalProgressPoint[],
  day: ReaderDay,
): GoalForecast {
  const left = 100 - progress;
  const velocity = velocityOf(history, day);
  // In the last week, all that is left: no rate a week can ask for more.
  const required =
    window && window.daysLeft > 0 ? left / Math.max(1, window.daysLeft / 7) : undefined;
  const days = velocity !== undefined && velocity > 0 ? Math.ceil((left / velocity) * 7) : Infinity;
  return {
    velocity,
    required,
    finish: days <= FORECAST_DAYS ? addDays(day.today, days) : undefined,
  };
}
