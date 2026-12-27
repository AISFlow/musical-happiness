/**
 * The room a page's hours keep: the minutes free before and after each slot,
 * and the most bookings of a day. The server keeps them with each window
 * (`BookingWindow`); the editor sets them for the page as a whole, and leaves
 * those that differ from window to window (set through the API, say) as they
 * are until its host writes one for all.
 */
import { BOOKING } from '$lib/api/contract-bounds.ts';
import type { BookingWindow } from '$lib/state/booking-types.ts';

/** The bounds the server holds the room of a window to. */
export const ROOM_LIMITS = {
  bufferMinutes: BOOKING.bufferMinutesMax,
  perDay: BOOKING.perDayMax,
} as const;

/** What of its room a window says. */
export type RoomMember = 'bufferBeforeMinutes' | 'bufferAfterMinutes' | 'maxBookingsPerDay';

/** One member of the room, for every window of a page. */
export interface RoomEntry {
  /** What each window has; `null` for no bound, for an empty field, and where they differ. */
  value: number | null;
  /** Whether the windows differ, and nothing was written for all of them since. */
  varies: boolean;
}

export type Room = Record<RoomMember, RoomEntry>;

/** The room the windows of a page keep, as its editor opens on it. */
export function roomOf(windows: readonly BookingWindow[]): Room {
  const entry = (member: RoomMember, none: number | null): RoomEntry => {
    const [value = none, ...others] = new Set(windows.map((window) => window[member] ?? none));
    return others.length > 0 ? { value: null, varies: true } : { value, varies: false };
  };
  return {
    bufferBeforeMinutes: entry('bufferBeforeMinutes', 0),
    bufferAfterMinutes: entry('bufferAfterMinutes', 0),
    maxBookingsPerDay: entry('maxBookingsPerDay', null),
  };
}

/** `window` with the room written for every window of the page; what varies stays its own. */
export function withRoom(window: BookingWindow, room: Room): BookingWindow {
  const said = (member: RoomMember) =>
    room[member].varies ? window[member] : (room[member].value ?? undefined);
  return {
    ...window,
    bufferBeforeMinutes: said('bufferBeforeMinutes'),
    bufferAfterMinutes: said('bufferAfterMinutes'),
    maxBookingsPerDay: said('maxBookingsPerDay'),
  };
}
