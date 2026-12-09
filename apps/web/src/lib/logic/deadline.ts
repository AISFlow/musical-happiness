/**
 * Deadlines of whole days that end in a time zone of their own, as the server
 * keeps them (`scheduling/deadline.rs`): UTC, or Anywhere on Earth (AoE,
 * UTC−12, the last place a day ends). The day `2026-03-05` due AoE ends at
 * `2026-03-05T23:59:59-12:00`: `2026-03-06 20:59:59` in Seoul. A deadline in
 * the reader's own zone (`local`) ends at their midnight and needs no note.
 *
 * Here: the moment such a day ends, and how far it is from now, in words of
 * the reader's language.
 */
import type { CalendarDate, DateValue } from './dates.ts';
import type { DeadlineTzMode } from './wire.ts';

/** The modes whose days end somewhere other than the reader's zone. */
export type FixedDeadlineMode = Exclude<DeadlineTzMode, 'local'>;

const OFFSET_HOURS: Record<FixedDeadlineMode, number> = { utc: 0, aoe: -12 };

/** Whether days of `mode` end somewhere of their own, to be noted beside them. */
export function isFixedDeadline(mode: DeadlineTzMode | undefined): mode is FixedDeadlineMode {
  return mode === 'utc' || mode === 'aoe';
}

/** The moment, in milliseconds since the epoch, the day `day` ends as a deadline of `mode` (its 23:59:59 there). */
export function dayDeadline(day: CalendarDate, mode: FixedDeadlineMode): number {
  const [year = 0, month = 1, date = 1] = day.split('-').map(Number);
  return Date.UTC(year, month - 1, date, 23, 59, 59) - OFFSET_HOURS[mode] * 3_600_000;
}

/**
 * The moment the day a date value is due on ends as a deadline of `mode`: the
 * last day of a range, as the server takes it. None for a value of moments,
 * which ends where it says.
 */
export function valueDeadline(value: DateValue, mode: FixedDeadlineMode): number | undefined {
  const day = (value.to ?? value.from)?.date;
  return day === undefined ? undefined : dayDeadline(day, mode);
}

const relativeFormats = new Map<string, Intl.RelativeTimeFormat>();

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** How far `end` is from `now`, in the largest whole unit: `in 2 days`, `3 hours ago`, `in 5 minutes`. */
export function untilDeadline(end: number, now: number, locale: string): string {
  let format = relativeFormats.get(locale);
  if (!format) {
    format = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
    relativeFormats.set(locale, format);
  }
  const left = end - now;
  const size = Math.abs(left);
  const sign = left < 0 ? -1 : 1;
  if (size >= DAY) return format.format(sign * Math.floor(size / DAY), 'day');
  if (size >= HOUR) return format.format(sign * Math.floor(size / HOUR), 'hour');
  return format.format(sign * Math.floor(size / MINUTE), 'minute');
}
