/**
 * A routine's view changed on the client: a day written before the server
 * answers (its streak moved by as much as the days it holds say), the
 * server's answer of one day merged into the days already read, the order of
 * a list, and the step and text of a value. What the days add up to is in
 * `logic/routine-consistency.ts`.
 */
import { weeklyStreak } from '$lib/logic/routine-days.ts';
import type { RoutineLog, RoutineView } from '$lib/state/routine-types.ts';

function streakOf(view: RoutineView, logs: readonly RoutineLog[], today: string) {
  return weeklyStreak(logs, today, view.kind, view.targetValue, view.targetDaysPerWeek);
}

function withLog(
  logs: readonly RoutineLog[],
  date: string,
  log: RoutineLog | undefined,
): RoutineLog[] {
  const rest = logs.filter((one) => one.date !== date);
  return (log ? [...rest, log] : rest).sort((a, b) => a.date.localeCompare(b.date));
}

/**
 * `view` with the reader's `date` written as `log` (none: taken away). The
 * days read reach back a year, the server's streak two: the streak moves by
 * the difference the change makes to the year's, which is exact unless the
 * run is longer than a year, and then the answer sets it right.
 */
export function withDay(
  view: RoutineView,
  date: string,
  log: RoutineLog | undefined,
  today: string,
): RoutineView {
  const logs = withLog(view.logs, date, log);
  const before = streakOf(view, view.logs, today);
  const after = streakOf(view, logs, today);
  const current = Math.max(0, view.currentWeeklyStreak + after.current - before.current);
  const next: RoutineView = {
    ...view,
    logs,
    currentWeeklyStreak: current,
    bestWeeklyStreak: Math.max(current, view.bestWeeklyStreak + after.best - before.best),
    thisWeekDone: after.thisWeekDone,
  };
  if (date === today) next.todayLog = log ?? null;
  return next;
}

/** The server's `answer` after a write of `date`: its days are that one alone. */
export function merged(view: RoutineView, answer: RoutineView, date: string): RoutineView {
  const log = answer.logs.find((one) => one.date === date);
  return { ...answer, logs: answer.archivedAt ? [] : withLog(view.logs, date, log) };
}

export interface PendingDay {
  readonly date: string;
  readonly before: RoutineLog | undefined;
  readonly log: RoutineLog | undefined;
}

/**
 * Merges `answer` for `date` while preserving any still-pending day writes on
 * the same routine without double-counting their streak deltas.
 */
export function reconciled(
  view: RoutineView,
  answer: RoutineView,
  date: string,
  pending: readonly PendingDay[],
  today: string,
): RoutineView {
  let baseLogs = view.logs;
  for (const one of pending) {
    baseLogs = withLog(baseLogs, one.date, one.before);
  }
  let next = merged({ ...view, logs: baseLogs }, answer, date);
  if (next.archivedAt) return next;
  for (const one of pending) {
    next = withDay(next, one.date, one.log, today);
  }
  return next;
}

/** Whether `answer` from writing `date` disagrees that `date` is still today on the server. */
export function todayMismatch(answer: RoutineView, date: string): boolean {
  const written = answer.logs.find((one) => one.date === date);
  const todayLog = answer.todayLog;
  return todayLog ? todayLog.date !== date : written !== undefined;
}

/** Normalizes a day note to the characters the server accepts (newlines kept, tabs to spaces). */
export function cleanNote(raw: string): string {
  const cleaned = raw
    .replaceAll('\r\n', '\n')
    .replaceAll('\r', '\n')
    .replaceAll('\t', ' ')
    .replace(/(?!\n)\p{Cc}/gu, '')
    .trim();
  const chars = Array.from(cleaned);
  return chars.length > 280 ? chars.slice(0, 280).join('').trimEnd() : cleaned;
}

/** The order of the list: those not archived by their place, then the archived. */
export function ordered(routines: readonly RoutineView[]): RoutineView[] {
  return [...routines].sort(
    (a, b) =>
      Number(Boolean(a.archivedAt)) - Number(Boolean(b.archivedAt)) ||
      a.sortOrder - b.sortOrder ||
      a.createdAt - b.createdAt,
  );
}

/** What one tap of a metric's stepper adds: a fine step for a small target. */
export function stepOf(target: number): number {
  if (target < 3) return 0.5;
  if (target <= 20) return 1;
  if (target <= 200) return 5;
  return 10 ** (Math.floor(Math.log10(target)) - 1);
}

/** A value as the reader reads it: at most two decimals, in their locale. */
export function valueText(value: number, locale: string): string {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value);
}
