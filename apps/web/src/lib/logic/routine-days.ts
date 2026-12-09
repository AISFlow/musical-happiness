/**
 * The days of routines as the server counts them (`crates/model/src/routine`):
 * `YYYY-MM-DD` texts, ISO weeks from Monday, a day done when a habit is
 * checked or a metric reaches its target, and the weekly streak, where the
 * week of today counts once met and never breaks the weeks before it. Every
 * reckoning is on the calendar alone (`dates.ts`), so the device's time zone
 * changes nothing: the server says which day is today.
 */

import {
  addDays as addCalendarDays,
  daysBetween as calendarDaysBetween,
  parseCalendarDate,
  type CalendarDate,
} from './dates.ts';

export type RoutineKindWord = 'check' | 'metric';

/** A `YYYY-MM-DD` the server sent: a day on the calendar. */
const day = (date: string) => date as CalendarDate;

/** Whether `date` is a real `YYYY-MM-DD`. */
export function isDate(date: string): boolean {
  return parseCalendarDate(date) !== undefined;
}

/** `date` moved by `days` (negative: back). */
export function addDays(date: string, days: number): string {
  return addCalendarDays(day(date), days);
}

/** Days from `from` to `to`; negative when `to` is before. */
export function daysBetween(from: string, to: string): number {
  return calendarDaysBetween(day(from), day(to));
}

/** 0 for Monday to 6 for Sunday. */
export function isoWeekday(date: string): number {
  // 1970-01-05 was a Monday.
  return ((daysBetween('1970-01-05', date) % 7) + 7) % 7;
}

/** The Monday of the ISO week of `date`. */
export function mondayOf(date: string): string {
  return addDays(date, -isoWeekday(date));
}

/** Whether a day with `value` is done for a routine of `kind` with `target`. */
export function isDone(kind: RoutineKindWord, target: number, value: number): boolean {
  return kind === 'check' ? value > 0 : value >= target;
}

/** Days a member writes: today and the 13 days before it. */
export const BACKFILL_DAYS = 14;

/** Whether `date` may be written on `today`. */
export function isWritable(date: string, today: string): boolean {
  const back = daysBetween(date, today);
  return back >= 0 && back < BACKFILL_DAYS;
}

export interface DayValue {
  readonly date: string;
  readonly value: number;
}

export interface WeeklyStreak {
  readonly current: number;
  readonly best: number;
  readonly thisWeekDone: number;
}

/** How many weeks a streak reads back, this week included (the server's). */
export const STREAK_WEEKS = 106;

/**
 * The streak of `days` on `today` for a routine of `kind` with `target` and
 * `targetDays` a week, as the server reckons it from the same days.
 */
export function weeklyStreak(
  days: readonly DayValue[],
  today: string,
  kind: RoutineKindWord,
  target: number,
  targetDays: number,
): WeeklyStreak {
  const thisMonday = mondayOf(today);
  /** Days done in each week, by how many weeks before this one it is. */
  const done = new Map<number, number>();
  for (const one of days) {
    if (one.date > today || !isDone(kind, target, one.value)) continue;
    const back = daysBetween(mondayOf(one.date), thisMonday) / 7;
    if (back < 0) continue;
    done.set(back, (done.get(back) ?? 0) + 1);
  }
  const goal = Math.min(7, Math.max(1, targetDays));
  const met = (back: number) => (done.get(back) ?? 0) >= goal;
  let current = 0;
  for (let back = met(0) ? 0 : 1; back < STREAK_WEEKS && met(back); back += 1) current += 1;
  let best = 0;
  let run = 0;
  for (let back = STREAK_WEEKS - 1; back >= 0; back -= 1) {
    if (met(back)) {
      run += 1;
      best = Math.max(best, run);
    } else if (back > 0) {
      run = 0;
    }
  }
  return {
    current,
    best: Math.max(best, current),
    thisWeekDone: Math.min(7, done.get(0) ?? 0),
  };
}
