/**
 * Where the overdue cards of today's list are moved: to today, tomorrow, the
 * Monday after today, or a week from today, each reckoned from the day it is
 * on the reader's own clock.
 */
import { movedValue } from './calendar.ts';
import {
  addDays,
  dateOfInstant,
  daysBetween,
  daysOf,
  type CalendarDate,
  type DateValue,
} from './dates.ts';
import { dayDeadline, isFixedDeadline, valueDeadline, type FixedDeadlineMode } from './deadline.ts';
import { isoWeekday } from './routine-days.ts';
import type { DeadlineTzMode } from './wire.ts';

export const RESCHEDULE_PRESETS = ['today', 'tomorrow', 'nextMonday', 'inAWeek'] as const;
export type ReschedulePreset = (typeof RESCHEDULE_PRESETS)[number];

/** The day a preset stands for. On a Monday, the next one is a week away. */
export function rescheduleDay(preset: ReschedulePreset, today: CalendarDate): CalendarDate {
  switch (preset) {
    case 'today':
      return today;
    case 'tomorrow':
      return addDays(today, 1);
    case 'nextMonday':
      return addDays(today, 7 - isoWeekday(today));
    case 'inAWeek':
      return addDays(today, 7);
  }
}

/** The day `value` is due on for the reader: where its last day ends as a deadline of `mode`. */
export function dueDay(
  value: DateValue,
  timeZone: string,
  mode: DeadlineTzMode = 'local',
): CalendarDate | undefined {
  const end = isFixedDeadline(mode) ? valueDeadline(value, mode) : undefined;
  return end === undefined ? daysOf(value, timeZone)?.last : dateOfInstant(end, timeZone);
}

/**
 * The date whose end as a deadline of `mode` is on `day` for the reader. Where a change of the
 * clocks leaves `day` without one, it is the next that is: never one that is over by then.
 */
function dateDueOn(day: CalendarDate, mode: FixedDeadlineMode, timeZone: string): CalendarDate {
  const endsOn = (date: CalendarDate): CalendarDate =>
    dateOfInstant(dayDeadline(date, mode), timeZone);
  // Such a day ends on that day for the reader or up to two days later, and never before.
  let date = day;
  while (endsOn(date) > day) date = addDays(date, -1);
  return endsOn(date) === day ? date : addDays(date, 1);
}

/**
 * A due date moved whole so that it is due on `day` for the reader. A card is due on the last
 * day of a range, as the server reckons it, so that is the day which lands there: the range
 * keeps its length, and a time of day is kept. A whole day of a property whose deadlines are
 * in a zone of their own (`mode`) ends there, on what may be another day here.
 */
export function dueOn(
  value: DateValue,
  day: CalendarDate,
  timeZone: string,
  mode: DeadlineTzMode = 'local',
): DateValue {
  const days = daysOf(value, timeZone);
  const length = days ? daysBetween(days.first, days.last) : 0;
  const endsElsewhere = (value.to ?? value.from)?.date !== undefined && isFixedDeadline(mode);
  const last = endsElsewhere ? dateDueOn(day, mode, timeZone) : day;
  return movedValue(value, addDays(last, -length), timeZone);
}
