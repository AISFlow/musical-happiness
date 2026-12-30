/**
 * What a host does with the slots booked through a page: narrows them, by how they stand
 * and by who booked them, and saves those left as a table or as events of a calendar. Apart
 * from `booking-zones.ts`, as a guest's page loads none of these words.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvText } from '$lib/logic/csv.ts';
import type { DisplayContext } from '$lib/logic/format.ts';
import { foldLine, icsMoment, icsText } from '$lib/logic/ics.ts';
import { toDateTimeInput } from '$lib/logic/time.ts';
import { hasText } from '$lib/logic/wiki-text-match.ts';
import type { BookedSlot } from '$lib/state/booking-types.ts';

export const SLOT_FILTERS = ['upcoming', 'past', 'cancelled', 'all'] as const;
export type SlotFilter = (typeof SLOT_FILTERS)[number];

/** Whether `slot` is one of `filter` at `now`: one under way is still to come to its end. */
export function isOf(filter: SlotFilter, slot: BookedSlot, now: number): boolean {
  switch (filter) {
    case 'all':
      return true;
    case 'cancelled':
      return slot.status === 'cancelled';
    case 'upcoming':
      return slot.status === 'booked' && slot.slotEnd > now;
    case 'past':
      return slot.status === 'booked' && slot.slotEnd <= now;
  }
}

/** The slots whose guest or note has `query`. */
export const slotsWith = (slots: readonly BookedSlot[], query: string): BookedSlot[] =>
  slots.filter(({ guestName, guestEmail, note }) =>
    hasText([guestName, guestEmail, note].join('\n'), query),
  );

/**
 * The slots as a CSV file: when each is on the clock of `context`, who booked it, and how it
 * stands. When it is in UTC too: where the clocks go back within a slot, it ends on the
 * clock before it starts.
 */
export function bookedCsv(
  slots: readonly BookedSlot[],
  { timeZone }: Pick<DisplayContext, 'timeZone'>,
): string {
  const moment = (instant: number): string => toDateTimeInput(instant, timeZone).replace('T', ' ');
  const utc = (instant: number): string => new Date(instant).toISOString().replace('.000Z', 'Z');
  return csvText([
    [
      m.booking_csv_start(),
      m.booking_csv_end(),
      m.booking_csv_zone(),
      m.booking_csv_start_utc(),
      m.booking_csv_end_utc(),
      m.booking_csv_name(),
      m.booking_csv_email(),
      m.booking_csv_note(),
      m.booking_csv_status(),
    ],
    ...slots.map((slot) => [
      moment(slot.slotStart),
      moment(slot.slotEnd),
      timeZone,
      utc(slot.slotStart),
      utc(slot.slotEnd),
      slot.guestName,
      slot.guestEmail,
      slot.note,
      slot.status === 'cancelled' ? m.booking_slot_cancelled() : m.booking_slot_booked(),
    ]),
  ]);
}

/**
 * The slots as a calendar (RFC 5545), an event each, written at `now`. An event has the
 * `UID` of the guest's own invite (booking-invite.ts), so that a calendar that gets the file
 * again updates it; a cancelled one is a later word on the same event.
 */
export function bookedCalendar(title: string, slots: readonly BookedSlot[], now: number): string {
  const lines = [
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'PRODID:-//FVOCI//FVOCI//EN',
    'CALSCALE:GREGORIAN',
    `X-WR-CALNAME:${icsText(title)}`,
    ...slots.flatMap((slot) => [
      'BEGIN:VEVENT',
      `UID:${icsText(slot.id)}@fvoci`,
      `DTSTAMP:${icsMoment(now)}`,
      `DTSTART:${icsMoment(slot.slotStart)}`,
      `DTEND:${icsMoment(slot.slotEnd)}`,
      `SUMMARY:${icsText(`${title} · ${slot.guestName}`)}`,
      `DESCRIPTION:${icsText([slot.guestEmail, slot.note].filter(Boolean).join('\n\n'))}`,
      ...(slot.status === 'cancelled' ? ['SEQUENCE:1', 'STATUS:CANCELLED'] : ['STATUS:CONFIRMED']),
      'END:VEVENT',
    ]),
    'END:VCALENDAR',
  ];
  return `${lines.map(foldLine).join('\r\n')}\r\n`;
}
