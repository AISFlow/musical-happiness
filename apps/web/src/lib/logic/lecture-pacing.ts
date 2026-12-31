/**
 * How long the lectures of a course take a learner who plays them at a speed and goes over
 * each one afterwards, and what that makes of a schedule: what a day has to hold until the
 * target date, the date a day's worth ends on, how far that is from the exams, and the days
 * of the course one by one.
 *
 * Nothing here moves a date by itself: a preview tells what a redistribution would do.
 */
import {
  distributeUnits,
  isValidStudyDays,
  MAX_SCHEDULE_SPAN_DAYS,
  studyDaysIncludes,
  type AmountUnit,
} from './course-schedule.ts';
import { addDays, daysBetween, LAST_DATE, parseCalendarDate, type CalendarDate } from './dates.ts';

export const PLAY_SPEEDS: readonly number[] = [0.75, 1, 1.25, 1.4, 1.5, 1.75, 2];
/** Minutes kept after each lecture for going over it. */
export const REVIEW_BUFFERS: readonly number[] = [0, 15, 30, 45, 60];

export interface LecturePace {
  readonly speed: number;
  readonly bufferMin: number;
}

export const AS_RECORDED: LecturePace = { speed: 1, bufferMin: 0 };

/** Where the browser keeps a learner's pace: of a course, or of `today`, all courses at once. */
export const lecturePaceKey = (userId: string, courseId: string): string =>
  `fvoci:lecture-pace:${userId}:${courseId}`;

/** The pace that was kept as `value`; as recorded for whatever is none. */
export function lecturePaceOf(value: unknown): LecturePace {
  if (typeof value !== 'object' || value === null) return AS_RECORDED;
  const speed = 'speed' in value ? PLAY_SPEEDS.find((one) => one === value.speed) : undefined;
  const bufferMin =
    'bufferMin' in value ? REVIEW_BUFFERS.find((one) => one === value.bufferMin) : undefined;
  return {
    speed: speed ?? AS_RECORDED.speed,
    bufferMin: bufferMin ?? AS_RECORDED.bufferMin,
  };
}

/** `1.0x`, `1.25x`. */
export const speedLabel = (speed: number): string =>
  `${Number.isInteger(speed) ? speed.toFixed(1) : speed}x`;

/** Minutes to play `minutes` at `speed`. Counted in hundredths: 42 / 1.4 is over 30 in floats. */
export const minutesAtSpeed = (minutes: number, speed: number): number =>
  Math.ceil((minutes * 100) / Math.round(speed * 100));

export interface StudyUnit {
  readonly unitId: string;
  readonly amount: number | null;
  readonly amountUnit: AmountUnit | null;
  readonly completed: boolean;
}

export interface StudyLoad {
  readonly lectures: number;
  /** The lectures whose length is known: the others count for no minutes. */
  readonly timed: number;
  readonly rawMinutes: number;
  /** At the speed, with the time to go over each timed lecture. */
  readonly minutes: number;
}

type TimedUnit = Pick<StudyUnit, 'amount' | 'amountUnit'>;

/** The minutes of each of `units` that has some. */
const lengthsOf = (units: readonly TimedUnit[]): number[] =>
  units
    .filter((unit) => unit.amountUnit === 'minutes')
    .map((unit) => unit.amount ?? 0)
    .filter((amount) => Number.isFinite(amount) && amount > 0);

/** What `timed` lectures of `minutes` together take: played at the speed, and gone over. */
const effectiveMinutes = (minutes: number, timed: number, pace: LecturePace): number =>
  minutesAtSpeed(minutes, pace.speed) + timed * pace.bufferMin;

export function studyLoad(units: readonly TimedUnit[], pace: LecturePace): StudyLoad {
  const lengths = lengthsOf(units);
  const rawMinutes = lengths.reduce((sum, amount) => sum + amount, 0);
  return {
    lectures: units.length,
    timed: lengths.length,
    rawMinutes,
    minutes: effectiveMinutes(rawMinutes, lengths.length, pace),
  };
}

/** What each of `days` study days has to hold for `load` to be done; undefined without a day. */
export function dailyNeed(
  load: StudyLoad,
  days: number,
): { readonly lectures: number; readonly minutes: number } | undefined {
  if (days <= 0) return undefined;
  return {
    lectures: Math.ceil((load.lectures * 10) / days) / 10,
    minutes: Math.ceil(load.minutes / days),
  };
}

/** What a learner means to do each study day. */
export interface DailyGoal {
  readonly kind: 'lectures' | 'minutes';
  readonly perDay: number;
}

export const GOAL_BOUNDS: Readonly<Record<DailyGoal['kind'], { min: number; max: number }>> = {
  lectures: { min: 1, max: 20 },
  minutes: { min: 30, max: 480 },
};

/** The day a daily goal ends on. */
export interface GoalTarget {
  readonly date: CalendarDate;
  /**
   * The minutes of the fullest day of two lectures or more, where dealing the units out until
   * `date` gives one more than the goal; undefined where every such day keeps to it.
   */
  readonly peakMinutes: number | undefined;
  /**
   * The most lectures a day is given, where that is more than a goal of lectures: short ones
   * after long ones come together. `peakMinutes` is then what such a day takes at most, and 0
   * where a lecture of such a day has no known length: its minutes are of the others alone.
   */
  readonly peakLectures?: number;
}

/** Days tried after the fewest, for one the units are dealt out over within the goal. */
const EXTRA_DAYS = 2;

/** The fewest days that hold `units` in their order, whole, none past `perDay` minutes for a second. */
function packedDays(units: readonly TimedUnit[], pace: LecturePace, perDay: number): number {
  let days = 0;
  let there = { minutes: 0, timed: 0 };
  for (const minutes of lengthsOf(units)) {
    const next = { minutes: there.minutes + minutes, timed: there.timed + 1 };
    const isFull = there.timed > 0 && effectiveMinutes(next.minutes, next.timed, pace) > perDay;
    if (isFull || days === 0) days += 1;
    there = isFull ? { minutes, timed: 1 } : next;
  }
  return days;
}

/** What each day comes to that `units` are dealt out over. */
function dealtLoads(
  units: readonly StudyUnit[],
  window: RedistributionWindow,
  pace: LecturePace,
): StudyLoad[] {
  const dealt = new Map(distributeUnits(units, window.from, window.target, window.studyDays));
  const days = new Map<string, StudyUnit[]>();
  for (const unit of units) {
    const date = dealt.get(unit.unitId) ?? '';
    days.set(date, [...(days.get(date) ?? []), unit]);
  }
  return [...days.values()].map((there) => studyLoad(there, pace));
}

/** The minutes of the fullest day of two timed lectures or more; 0 where no day has two. */
const fullestShared = (loads: readonly StudyLoad[]): number =>
  Math.max(0, ...loads.filter(({ timed }) => timed > 1).map(({ minutes }) => minutes));

/**
 * The study day `units`, what is left in the order of the outline, are done on with `goal`
 * kept from `start` on; undefined where nothing is left to count, the goal is out of its
 * bounds, or the day is past the longest schedule.
 *
 * Minutes are counted as whole lectures a day: four of 45 take four days of 60, not the three
 * their sum makes. A redistribution deals by the share of the whole a lecture is, which may
 * still put two on one day, a short one before a long one above all: a day or two more is
 * given for that where it helps, and else the fullest day is told (`peakMinutes`). Waiting for
 * a day count that parts every pair would make months of a course for one short lecture. So
 * it is with a goal of lectures: its day is the one the count makes, and the most lectures
 * that dealing by length puts on one day are told (`peakLectures`).
 */
export function targetOfGoal(
  units: readonly StudyUnit[],
  pace: LecturePace,
  goal: DailyGoal,
  start: CalendarDate,
  studyDays: number,
): GoalTarget | undefined {
  const { min, max } = GOAL_BOUNDS[goal.kind];
  if (!Number.isInteger(goal.perDay) || goal.perDay < min || goal.perDay > max) return undefined;
  if (goal.kind === 'lectures') {
    const date = studyDayFrom(start, Math.ceil(units.length / goal.perDay), studyDays);
    if (!date) return undefined;
    const loads = dealtLoads(units, { from: start, target: date, studyDays }, pace);
    const peakLectures = Math.max(...loads.map(({ lectures }) => lectures));
    if (peakLectures <= goal.perDay) return { date, peakMinutes: undefined };
    const fullest = loads.filter(({ lectures }) => lectures === peakLectures);
    const isKnown = fullest.every(({ timed, lectures }) => timed === lectures);
    const peakMinutes = isKnown ? Math.max(...fullest.map(({ minutes }) => minutes)) : 0;
    return { date, peakLectures, peakMinutes };
  }
  const fewest = packedDays(units, pace, goal.perDay);
  let first: GoalTarget | undefined;
  for (let extra = 0; extra <= EXTRA_DAYS; extra += 1) {
    const date = studyDayFrom(start, fewest + extra, studyDays);
    if (!date) break;
    const window = { from: start, target: date, studyDays };
    const peakMinutes = fullestShared(dealtLoads(units, window, pace));
    if (peakMinutes <= goal.perDay) return { date, peakMinutes: undefined };
    first ??= { date, peakMinutes };
  }
  return first;
}

/** The `nth` study day from `start` on, `start` among them; none is after the last date there is. */
function studyDayFrom(
  start: CalendarDate,
  nth: number,
  studyDays: number,
): CalendarDate | undefined {
  if (!isValidStudyDays(studyDays)) return undefined;
  const most = Math.min(MAX_SCHEDULE_SPAN_DAYS, daysBetween(start, LAST_DATE));
  if (nth < 1) return undefined;
  let left = nth;
  for (let offset = 0; offset <= most; offset += 1) {
    const day = addDays(start, offset);
    if (studyDaysIncludes(studyDays, day)) left -= 1;
    if (left === 0) return day;
  }
  return undefined;
}

/** The first study day after `date`. */
export const nextStudyDay = (date: CalendarDate, studyDays: number): CalendarDate | undefined =>
  date === LAST_DATE ? undefined : studyDayFrom(addDays(date, 1), 1, studyDays);

export interface ExamLike {
  readonly id: string;
  readonly title: string;
  readonly examDate: string | null;
}

export interface ExamDay {
  readonly id: string;
  readonly title: string;
  readonly date: CalendarDate;
  /** Days from the day asked about to the exam; negative once it is over. */
  readonly days: number;
}

/** The exams that have a day, the earliest first, each with its distance from `from`. */
export function examDays(exams: readonly ExamLike[], from: CalendarDate): ExamDay[] {
  return exams
    .flatMap(({ id, title, examDate }) => {
      const date = parseCalendarDate(examDate ?? '');
      return date ? [{ id, title, date, days: daysBetween(from, date) }] : [];
    })
    .sort((a, b) => (a.date < b.date ? -1 : a.date > b.date ? 1 : a.title < b.title ? -1 : 1));
}

/** `D-142`, `D-Day`, `D+3`. */
export function dDayLabel(days: number): string {
  if (days === 0) return 'D-Day';
  return days > 0 ? `D-${days}` : `D+${-days}`;
}

export interface PlannedUnit extends StudyUnit {
  readonly scheduledDate: string | null;
  readonly effectiveDate: string | null;
}

export interface PlanSpan {
  readonly first: string;
  readonly last: string;
  /**
   * The most lectures, and the most minutes, that one of its days has: no minutes (0) where
   * a lecture of a day with the most of either has no known length. Its minutes are then of
   * the others alone, and the longest day is not known.
   */
  readonly peakLectures: number;
  readonly peakMinutes: number;
}

export interface RedistributionPreview {
  /** How many units are given another day than they have. */
  readonly moved: number;
  /** As it is now; undefined where none of the units has a day. */
  readonly before: PlanSpan | undefined;
  readonly after: PlanSpan;
}

export interface RedistributionWindow {
  readonly from: CalendarDate;
  readonly target: CalendarDate;
  readonly studyDays: number;
}

function planSpan(
  dated: readonly { unit: StudyUnit; date: string }[],
  pace: LecturePace,
): PlanSpan | undefined {
  const days = new Map<string, StudyUnit[]>();
  for (const { unit, date } of dated) days.set(date, [...(days.get(date) ?? []), unit]);
  const dates = [...days.keys()].sort();
  const [first] = dates;
  const last = dates.at(-1);
  if (first === undefined || last === undefined) return undefined;
  const loads = [...days.values()].map((units) => studyLoad(units, pace));
  const peakLectures = Math.max(...loads.map((load) => load.lectures));
  const most = Math.max(...loads.map((load) => load.minutes));
  const isKnown = loads
    .filter((load) => load.lectures === peakLectures || load.minutes === most)
    .every(({ timed, lectures }) => timed === lectures);
  return { first, last, peakLectures, peakMinutes: isKnown ? most : 0 };
}

/**
 * What a redistribution would make of `units`, given in the order of the outline: of the
 * learner's own dates (`mine`, what is left to study) or of the course's (`shared`, all of
 * it), as the server deals them out. Undefined where it has nothing to deal, or no day.
 */
export function previewRedistribution(
  units: readonly PlannedUnit[],
  scope: 'mine' | 'shared',
  window: RedistributionWindow,
  pace: LecturePace,
): RedistributionPreview | undefined {
  const dealt = scope === 'mine' ? units.filter((unit) => !unit.completed) : units;
  const next = new Map(distributeUnits(dealt, window.from, window.target, window.studyDays));
  const dated = (dateOf: (unit: PlannedUnit) => string | null | undefined) =>
    dealt.flatMap((unit) => {
      const date = dateOf(unit);
      return date ? [{ unit, date }] : [];
    });
  const now = (unit: PlannedUnit) => (scope === 'mine' ? unit.effectiveDate : unit.scheduledDate);
  const after = planSpan(
    dated((unit) => next.get(unit.unitId)),
    pace,
  );
  if (!after) return undefined;
  return {
    moved: dealt.filter((unit) => next.get(unit.unitId) !== now(unit)).length,
    before: planSpan(dated(now), pace),
    after,
  };
}

export type RoadmapFilter = 'all' | 'overdue' | 'today' | 'upcoming' | 'unscheduled';

export const ROADMAP_FILTERS: readonly RoadmapFilter[] = [
  'all',
  'overdue',
  'today',
  'upcoming',
  'unscheduled',
];

interface RoadmapUnit {
  readonly effectiveDate: string | null;
  readonly completed: boolean;
  readonly overdue: boolean;
}

function isIn(filter: RoadmapFilter, unit: RoadmapUnit, today: string): boolean {
  switch (filter) {
    case 'all':
      return true;
    case 'overdue':
      return unit.overdue;
    case 'today':
      return unit.effectiveDate === today;
    case 'upcoming':
      return unit.effectiveDate !== null && unit.effectiveDate > today;
    case 'unscheduled':
      return unit.effectiveDate === null;
  }
}

export interface RoadmapDay<Unit> {
  /** Null for the units without a day, which come last. */
  readonly date: string | null;
  readonly units: readonly Unit[];
  readonly exams: readonly ExamDay[];
}

/**
 * The days of a course in their order, each with the units the filter leaves in the order
 * given. An exam is a day of its own where nothing is to be studied on it, today's as well.
 */
export function roadmapDays<Unit extends RoadmapUnit>(
  units: readonly Unit[],
  exams: readonly ExamDay[],
  shown: { readonly filter: RoadmapFilter; readonly completed: boolean; readonly today: string },
): RoadmapDay<Unit>[] {
  const { filter, completed, today } = shown;
  const days = new Map<string | null, Unit[]>();
  for (const unit of units) {
    if (!isIn(filter, unit, today) || (unit.completed && !completed)) continue;
    days.set(unit.effectiveDate, [...(days.get(unit.effectiveDate) ?? []), unit]);
  }
  for (const { date } of exams) {
    const isShown =
      filter === 'all' ||
      (filter === 'upcoming' && date > today) ||
      (filter === 'today' && date === today);
    if (isShown && !days.has(date)) days.set(date, []);
  }
  return [...days]
    .sort(([a], [b]) => (a === null ? 1 : b === null ? -1 : a < b ? -1 : 1))
    .map(([date, there]) => ({
      date,
      units: there,
      exams: exams.filter((exam) => exam.date === date),
    }));
}
