/**
 * The invite of a slot booked: an iCalendar file (RFC 5545) of the one event,
 * which a guest adds to their calendar. Its `UID` is of the booking, so that
 * the file opened twice is one event; its moments are in UTC, which every
 * calendar shows on its own clock. It says no `METHOD`: a file that says it is
 * published has to name an organizer (RFC 5546), and nobody sends this one. It
 * tells what the page told whoever opened it, and nothing of the board behind
 * it: not the page's address either, whose token books slots.
 */
import { foldLine, icsMoment, icsText } from './ics.ts';

/** A slot booked, as its invite tells it. */
export interface BookingInvite {
  /** The booking's identifier. */
  readonly id: string;
  /** What the page is called. */
  readonly title: string;
  /** What is said of the slot: the lines of its description; none where it is empty. */
  readonly description: string;
  /** When it starts and ends, in milliseconds since the epoch. */
  readonly start: number;
  readonly end: number;
}

/** The invite of `booking`, as the file written at `now`. */
export function bookingInvite(booking: BookingInvite, now: number): string {
  const lines = [
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'PRODID:-//FVOCI//FVOCI//EN',
    'CALSCALE:GREGORIAN',
    'BEGIN:VEVENT',
    `UID:${icsText(booking.id)}@fvoci`,
    `DTSTAMP:${icsMoment(now)}`,
    `DTSTART:${icsMoment(booking.start)}`,
    `DTEND:${icsMoment(booking.end)}`,
    `SUMMARY:${icsText(booking.title)}`,
    ...(booking.description ? [`DESCRIPTION:${icsText(booking.description)}`] : []),
    'STATUS:CONFIRMED',
    'END:VEVENT',
    'END:VCALENDAR',
  ];
  return `${lines.map(foldLine).join('\r\n')}\r\n`;
}
