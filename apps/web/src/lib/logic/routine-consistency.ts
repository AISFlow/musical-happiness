/**
 * How steadily a routine is kept: its runs of days, how much of what it asks for was done, and
 * its last 12 weeks, week by week and by the day of the week. Weeks are the calendar's, from
 * Monday, as the routine asks for days a week; `today` is the reader's day, as the server says
 * it, and is not held against them until it is over.
 */
import {
  addDays,
  daysBetween,
  isDone,
  isoWeekday,
  mondayOf,
  type DayValue,
  type RoutineKindWord,
} from './routine-days.ts';

interface Kept {
  readonly kind: RoutineKindWord;
  readonly targetValue: number;
  readonly logs: readonly DayValue[];
}
type Asked = Kept & { readonly targetDaysPerWeek: number };

/** The days up to `today` on which the routine was done, the first one first. */
function doneDays(view: Kept, today: string): string[] {
  return view.logs
    .filter((log) => log.date <= today && isDone(view.kind, view.targetValue, log.value))
    .map((log) => log.date)
    .sort((a, b) => a.localeCompare(b));
}

/** The runs of days in a row among `days`, which are in order: the last day of each, and how many. */
function runsOf(days: readonly string[]): { last: string; length: number }[] {
  const runs: { last: string; length: number }[] = [];
  for (const date of days) {
    const run = runs.at(-1);
    if (run && daysBetween(run.last, date) === 1) {
      run.last = date;
      run.length += 1;
    } else {
      runs.push({ last: date, length: 1 });
    }
  }
  return runs;
}

const longest = (days: readonly string[]): number =>
  Math.max(0, ...runsOf(days).map(({ length }) => length));

/**
 * The most days in a row the routine was done, among the days read (a year of them). The
 * weekly streak of the server is another count: weeks that met their days.
 */
export function bestDayRun(view: Kept, today: string): number {
  return longest(doneDays(view, today));
}

const earliest = (dates: readonly string[]): string =>
  dates.reduce((first, date) => (date < first ? date : first));

const daysAsked = ({ targetDaysPerWeek }: Asked): number =>
  Math.min(7, Math.max(1, targetDaysPerWeek));

/**
 * The days since `window` that count: from when the routine was made (`madeOn`, or the first
 * day filled in, done or not, if that is earlier) to yesterday, or to today once it is done.
 */
function countedDays(
  view: Kept,
  today: string,
  madeOn: string,
  window: string,
): { done: string[]; from: string; to: string } {
  const done = doneDays(view, today);
  const begun = earliest([madeOn, ...view.logs.map((log) => log.date)]);
  return {
    done,
    from: begun > window ? begun : window,
    to: done.at(-1) === today ? today : addDays(today, -1),
  };
}

/** How many days the rate looks back, today among them. */
const RATE_DAYS = 30;

/**
 * How much of what the routine asks for since `window` (the last 30 days) was done, in percent,
 * week by week: the days done in a week count up to the days it asks for, so that a week over
 * its target makes up for no other, and one that met it lacks nothing, whichever days those
 * were. Of a week that is not all there, the days missing are taken for done: those before
 * `window`, before the routine began and those to come. What such a week still asks for is
 * what could no longer be made up. Undefined while no week asks for a day.
 */
export function completionRate(
  view: Asked,
  today: string,
  madeOn: string,
  window = addDays(today, 1 - RATE_DAYS),
): number | undefined {
  const { done, from, to } = countedDays(view, today, madeOn, window);
  const target = daysAsked(view);
  let asked = 0;
  let kept = 0;
  for (let monday = mondayOf(from); monday <= to; monday = addDays(monday, 7)) {
    const sunday = addDays(monday, 6);
    const first = monday > from ? monday : from;
    const last = sunday < to ? sunday : to;
    const due = Math.max(0, target - (6 - daysBetween(first, last)));
    asked += due;
    kept += Math.min(due, done.filter((date) => date >= first && date <= last).length);
  }
  return asked > 0 ? Math.round((kept / asked) * 100) : undefined;
}

/** The weeks looked back on, this one among them: 84 days, those to come with them. */
export const CONSISTENCY_WEEKS = 12;

export interface ConsistencyWeek {
  readonly monday: string;
  /** The days it was done on. */
  readonly done: number;
  /** How much of what the week asks for was done: 0 nothing, 4 all of it. */
  readonly level: 0 | 1 | 2 | 3 | 4;
  /** Over before the routine began: nothing was asked for. */
  readonly before: boolean;
}

export interface Consistency {
  /** The oldest week first. */
  readonly weeks: readonly ConsistencyWeek[];
  /** From Monday, how often it was done of the times the day came by. */
  readonly weekdays: readonly { readonly done: number; readonly days: number }[];
  /** In percent, as `completionRate` reckons it. */
  readonly rate: number | undefined;
  /** Days in a row up to today, or to yesterday while today is open. */
  readonly run: number;
  /** The most days in a row in these weeks, the run it is on with them. */
  readonly best: number;
}

function levelOf(done: number, asked: number): ConsistencyWeek['level'] {
  if (done === 0) return 0;
  if (done >= asked) return 4;
  const share = done / asked;
  return share < 1 / 3 ? 1 : share < 2 / 3 ? 2 : 3;
}

export function consistencyOf(view: Asked, today: string, madeOn: string): Consistency {
  const window = addDays(mondayOf(today), -7 * (CONSISTENCY_WEEKS - 1));
  const { done, from, to } = countedDays(view, today, madeOn, window);
  const within = done.filter((date) => date >= window);
  const asked = daysAsked(view);
  const weeks = Array.from({ length: CONSISTENCY_WEEKS }, (_, at): ConsistencyWeek => {
    const monday = addDays(window, at * 7);
    const sunday = addDays(monday, 6);
    const kept = within.filter((date) => date >= monday && date <= sunday).length;
    return { monday, done: kept, level: levelOf(kept, asked), before: sunday < from };
  });
  const counted = Array.from({ length: Math.max(0, daysBetween(from, to) + 1) }, (_, at) =>
    addDays(from, at),
  );
  const weekdays = Array.from({ length: 7 }, (_, weekday) => ({
    done: within.filter((date) => isoWeekday(date) === weekday).length,
    days: counted.filter((date) => isoWeekday(date) === weekday).length,
  }));
  const last = runsOf(done).at(-1);
  const run = last && last.last >= addDays(today, -1) ? last.length : 0;
  const rate = completionRate(view, today, madeOn, window);
  return { weeks, weekdays, rate, run, best: Math.max(run, longest(within)) };
}
