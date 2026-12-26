/**
 * Where the overdue cards of today's list are moved: to today, tomorrow, the
 * Monday after today, or a week from today, each reckoned from the day it is
 * on the reader's own clock.
 */
import { isoWeekday } from './routine-days.ts';
import { addDays, daysBetween, daysOf, type CalendarDate, type DateValue } from './dates.ts';
import { movedValue } from './calendar.ts';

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

/**
 * A due date moved whole so that it is due on `day`. A card is due on the last day of a
 * range, as the server reckons it, so that is the day which lands there: the range keeps
 * its length, and a time of day is kept.
 */
export function dueOn(value: DateValue, day: CalendarDate, timeZone: string): DateValue {
  const days = daysOf(value, timeZone);
  const length = days ? daysBetween(days.first, days.last) : 0;
  return movedValue(value, addDays(day, -length), timeZone);
}
