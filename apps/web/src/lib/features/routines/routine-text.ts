/**
 * The words of a routine's days: a day's date, its value with the unit, and
 * the line a grass cell or a day's button says, in the reader's language.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isDone } from '$lib/logic/routine-days.ts';
import type { RoutineLog, RoutineView } from '$lib/state/routine-types.ts';

import { valueText } from './routine-view.ts';

/** `YYYY-MM-DD` as a date on the calendar, never moved by the device's time zone. */
export function dateText(date: string, locale: string, weekday = true): string {
  const [y, mo, d] = date.split('-').map(Number) as [number, number, number];
  return new Intl.DateTimeFormat(locale, {
    month: 'short',
    day: 'numeric',
    ...(weekday ? { weekday: 'short' } : {}),
    timeZone: 'UTC',
  }).format(new Date(Date.UTC(y, mo - 1, d)));
}

/** A value with its unit: `7.5 시간`. */
export function amountText(value: number, unit: string, locale: string): string {
  const number = valueText(value, locale);
  return unit ? `${number} ${unit}` : number;
}

/** What the reader did that day, in words. */
export function dayState(
  routine: Pick<RoutineView, 'kind' | 'targetValue' | 'unit'>,
  log: Pick<RoutineLog, 'value'> | undefined,
  locale: string,
): string {
  if (!log || !(log.value > 0)) return m.routine_day_none();
  if (routine.kind === 'check') return m.routine_day_done();
  const amount = amountText(log.value, routine.unit, locale);
  return isDone(routine.kind, routine.targetValue, log.value)
    ? `${amount}, ${m.routine_day_done()}`
    : amount;
}

/** The whole line of a day: date, what was done, and the note. */
export function dayLine(
  routine: Pick<RoutineView, 'kind' | 'targetValue' | 'unit'>,
  date: string,
  log: RoutineLog | undefined,
  locale: string,
): string {
  const parts = [dateText(date, locale), dayState(routine, log, locale)];
  if (log?.note) parts.push(log.note);
  return parts.join(' · ');
}

/** `done` of the week's `target` days; English says "day" when the target is one. */
export function weekProgressText(done: number, target: number): string {
  return target === 1
    ? m.routine_week_progress_one({ done })
    : m.routine_week_progress({ done, target });
}

/** A target of `count` days a week, as the editor offers it. */
export function daysAWeekText(count: number): string {
  return count === 1 ? m.routine_days_option_one() : m.routine_days_option({ count });
}

/** The `count` days a member checked in this week. */
export function daysThisWeekText(count: number): string {
  return count === 1 ? m.routine_team_week_one() : m.routine_team_week({ count });
}
