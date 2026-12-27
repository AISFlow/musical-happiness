/**
 * A whole trip as an iCalendar file (RFC 5545), written with the conventions of `ics.ts`:
 * the trip as a span of days, each dated day as an all-day event that lists its stops, and
 * each stop with a time as an event of its own. A stop's times are the clocks of the place
 * (`trip-wire.ts`), so they are written without a zone: 09:00 stays 09:00 on the traveler's
 * phone wherever it is. A stop lasts an hour, or until the next one with a later time.
 *
 * The `UID`s are those of the server's own export (`trip_exports.rs`), so that a calendar
 * given either file updates the events it has in place of adding them twice.
 */
import { addDays, daysBetween, parseCalendarDate, type CalendarDate } from './dates.ts';
import { foldLine, icsMoment, icsText, icsUrl } from './ics.ts';
import { placeName, type TimelineDay } from './trip-timeline.ts';
import type { TripNotePlace } from './trip-wire.ts';

export interface TripCalendar {
  tripId: string;
  title: string;
  startDate?: string | null | undefined;
  endDate?: string | null | undefined;
  days: readonly TimelineDay[];
  /** What a day is called, by its note. */
  nameOf: (noteId: string) => string;
}

const STOP_MINUTES = 60;
const DAY_MINUTES = 24 * 60;
/** The last day a year of four digits has: an end after it is told by how long it takes. */
const LAST_DAY = '9999-12-31';

const compact = (date: CalendarDate): string => date.replaceAll('-', '');
const dateOf = (text: string | null | undefined): CalendarDate | undefined =>
  text ? parseCalendarDate(text) : undefined;

/** The minutes from midnight to a clock `HH:MM`; undefined for anything else. */
function clock(time: string | null | undefined): number | undefined {
  const match = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(time ?? '');
  return match ? Number(match[1]) * 60 + Number(match[2]) : undefined;
}

/** `minutes` after the midnight `date` starts with, on the clock there: maybe the day after. */
function floating(date: CalendarDate, minutes: number): string {
  const day = minutes >= DAY_MINUTES ? addDays(date, 1) : date;
  const at = minutes % DAY_MINUTES;
  const two = (value: number): string => String(value).padStart(2, '0');
  return `${compact(day)}T${two(Math.floor(at / 60))}${two(at % 60)}00`;
}

/** Whole days, which leave the reader free in between: a calendar takes others for busy. */
const allDay = (first: CalendarDate, last: CalendarDate): string[] => [
  `DTSTART;VALUE=DATE:${compact(first)}`,
  last === LAST_DAY
    ? `DURATION:P${String(daysBetween(first, last) + 1)}D`
    : `DTEND;VALUE=DATE:${compact(addDays(last, 1))}`,
  'TRANSP:TRANSPARENT',
];

function stopLines(date: CalendarDate, place: TripNotePlace, start: number, end: number): string[] {
  const url = icsUrl(place.url ?? undefined);
  return [
    `UID:${icsText(`trip-place-${place.noteId}-${String(place.ordinal)}@fvoci`)}`,
    `DTSTART:${floating(date, start)}`,
    date === LAST_DAY && end >= DAY_MINUTES
      ? `DURATION:PT${String(end - start)}M`
      : `DTEND:${floating(date, end)}`,
    `SUMMARY:${icsText(placeName(place))}`,
    `LOCATION:${icsText(placeName(place))}`,
    `GEO:${place.lat.toFixed(6)};${place.lng.toFixed(6)}`,
    ...(url ? [`URL:${url}`] : []),
  ];
}

function dayEvents(day: TimelineDay, { title, nameOf }: TripCalendar): string[][] {
  const date = dateOf(day.dayDate);
  if (!date) return [];
  const stops = day.stops.map(({ place }) => ({ place, at: clock(place.time) }));
  const told = stops.map(({ place }) => [place.time, placeName(place)].filter(Boolean).join(' '));
  const events = [
    [
      `UID:${icsText(`trip-note-${day.noteId}@fvoci`)}`,
      ...allDay(date, date),
      `SUMMARY:${icsText([title, nameOf(day.noteId)].filter(Boolean).join(' · '))}`,
      ...(told.length > 0 ? [`DESCRIPTION:${icsText(told.join('\n'))}`] : []),
    ],
  ];
  for (const { place, at } of stops) {
    if (at === undefined) continue;
    const next = Math.min(
      ...stops.flatMap((one) => (one.at !== undefined && one.at > at ? one.at : [])),
    );
    events.push(stopLines(date, place, at, Math.min(at + STOP_MINUTES, next)));
  }
  return events;
}

/** The calendar file of `trip`, made at `now`; undefined where nothing of the trip has a date. */
export function tripIcs(trip: TripCalendar, now: number): string | undefined {
  const [start, end] = [
    dateOf(trip.startDate) ?? dateOf(trip.endDate),
    dateOf(trip.endDate) ?? dateOf(trip.startDate),
  ];
  const events = trip.days.flatMap((day) => dayEvents(day, trip));
  if (start && end) {
    const [first, last] = end < start ? [end, start] : [start, end];
    events.unshift([
      `UID:${icsText(`trip-${trip.tripId}@fvoci`)}`,
      ...allDay(first, last),
      `SUMMARY:${icsText(trip.title)}`,
    ]);
  }
  if (events.length === 0) return undefined;
  const stamp = `DTSTAMP:${icsMoment(now)}`;
  const lines = [
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'PRODID:-//FVOCI//trip//EN',
    'CALSCALE:GREGORIAN',
    `X-WR-CALNAME:${icsText(trip.title)}`,
    ...events.flatMap((event) => ['BEGIN:VEVENT', stamp, ...event, 'END:VEVENT']),
    'END:VCALENDAR',
  ];
  return `${lines.map(foldLine).join('\r\n')}\r\n`;
}
