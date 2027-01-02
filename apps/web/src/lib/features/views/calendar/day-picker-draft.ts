/** The times the draft of `DayPicker.svelte` starts from. */
import { DEFAULT_HOUR, instantOfWallTime } from '$lib/logic/date-entry.ts';
import { dateOfInstant, endOfDay, type CalendarDate, type DateValue } from '$lib/logic/dates.ts';

import { DEFAULT_DURATION_MS } from './time-grid-layout.ts';

/**
 * The start and end of a date of a card as its times are edited, on `day` and of the usual
 * length where it names none; `multiDayEnd` where it ends past the midnight after its start.
 */
export function draftTimes(
  value: DateValue,
  day: CalendarDate,
  zone: string,
): { startInstant: number; endInstant: number; multiDayEnd: boolean } {
  const start =
    value.from?.instant ?? instantOfWallTime({ date: day, hour: DEFAULT_HOUR, minute: 0 }, zone);
  const explicitEnd =
    value.to?.instant !== undefined && value.to.instant > start ? value.to.instant : undefined;
  return {
    startInstant: start,
    endInstant: explicitEnd ?? start + DEFAULT_DURATION_MS,
    multiDayEnd:
      explicitEnd !== undefined && explicitEnd > endOfDay(dateOfInstant(start, zone), zone),
  };
}
