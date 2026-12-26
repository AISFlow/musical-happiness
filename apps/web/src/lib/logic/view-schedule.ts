/**
 * The dated cards of a stretch of days as a Markdown list a reader pastes
 * elsewhere: a heading with what the list is of and the days it covers, then a
 * line a card, the earliest first, its day or days before its title.
 *
 * For the calendar and the Gantt chart, which say which days are in view: the
 * chart by where it is scrolled to (`daysInSight`).
 */
import { compareSpans, type Span } from './calendar.ts';
import { addDays, type CalendarDate } from './dates.ts';
import type { Days } from './dependencies.ts';
import type { Axis } from './gantt.ts';
import { markdownText } from './view-markdown.ts';

/**
 * The days of the axis whose middle is in sight, where what is in sight is
 * `room` wide and begins `left` from the start of the axis, both in rem;
 * undefined where there is room for none.
 */
export function daysInSight(axis: Axis, left: number, room: number): Days | undefined {
  // A box scrolled by whole pixels stops a hair away from the middle it was sent to.
  const hair = 0.01;
  const first = Math.max(0, Math.ceil((left - hair) / axis.dayWidth - 0.5));
  const last = Math.min(axis.days - 1, Math.floor((left + room + hair) / axis.dayWidth - 0.5));
  if (room <= 0 || last < first) return undefined;
  return { first: addDays(axis.first, first), last: addDays(axis.first, last) };
}

/** The spans with a day in `window`, by their days: the earliest first, then the longest. */
export function spansWithin(spans: readonly Span[], window: Days): Span[] {
  return spans
    .filter((span) => span.first <= window.last && span.last >= window.first)
    .sort(compareSpans);
}

/** A card of the list. */
export interface ScheduleItem extends Days {
  title: string;
  /** When on its one day it starts, on the reader's clock; undefined for a card without a time. */
  time: string | undefined;
}

export interface Schedule {
  /** What the list is of: the board and the view. */
  subject: readonly string[];
  /** The days the list covers. */
  window: Days;
  items: readonly ScheduleItem[];
  locale: string;
  /** The reader's today: a day of another year is written with its year. */
  today: CalendarDate;
  words: {
    /** What stands in place of the list where no card has a day in the window. */
    none: string;
    /** A day and a time on it. */
    at: (day: string, time: string) => string;
  };
}

/**
 * Noon of a day in UTC, for a formatter that reads it there. `Date.UTC` would read the
 * years 0 to 99 as 1900 to 1999.
 */
function noon(date: CalendarDate): Date {
  const day = new Date(0);
  day.setUTCFullYear(
    Number(date.slice(0, 4)),
    Number(date.slice(5, 7)) - 1,
    Number(date.slice(8, 10)),
  );
  day.setUTCHours(12);
  return day;
}

function daysFormat(locale: string, withYear: boolean): (days: Days) => string {
  const format = new Intl.DateTimeFormat(locale, {
    timeZone: 'UTC',
    calendar: 'gregory',
    month: 'long',
    day: 'numeric',
    ...(withYear ? { year: 'numeric' } : {}),
  });
  return ({ first, last }) =>
    first === last ? format.format(noon(first)) : format.formatRange(noon(first), noon(last));
}

export function scheduleMarkdown(schedule: Schedule): string {
  const { subject, window, items, locale, today, words } = schedule;
  const withoutYear = daysFormat(locale, false);
  const withYear = daysFormat(locale, true);
  const year = today.slice(0, 4);
  const thisYear = ({ first, last }: Days): boolean =>
    first.startsWith(year) && last.startsWith(year);

  // The days are the formatter's, not anyone's text: the one `~` of a range in Korean marks nothing.
  const heading = [...subject.map((part) => markdownText(part, ' ')), withYear(window)].join(' · ');
  const lines = items.map((item) => {
    const days = (thisYear(item) ? withoutYear : withYear)(item);
    const when =
      item.time !== undefined && item.first === item.last ? words.at(days, item.time) : days;
    // The days come first and in bold: no title is read as a heading or as another list.
    return `- **${when}** ${markdownText(item.title, ' ')}`;
  });
  return [`### ${heading}`, '', ...(lines.length > 0 ? lines : [words.none])].join('\n');
}
