/**
 * What booking pages of office hours need besides their calls: whether a page's
 * weekly hours hold together, its slots by the day they fall on for the reader,
 * and what a refusal tells its guest. A guest's page loads this module signed
 * out; what only the host's side names (a new page's settings, what a refused
 * change tells the host) is in `booking-host.ts`, so that page loads none of it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { isBackendError } from '$lib/state/backend.ts';
import type { BookingPageSettings, BookingWindow, OpenSlot } from '$lib/state/booking-types.ts';

/** The bounds the server holds a page to (`scheduling/booking.rs`). */
export const BOOKING_LIMITS = {
  titleChars: 200,
  descriptionChars: 2000,
  windows: 28,
  slotMinutes: { min: 10, max: 240 },
  daysAhead: { min: 1, max: 60 },
  nameChars: 100,
  emailChars: 254,
  noteChars: 1000,
} as const;

/** The days of the week, as a window names them: 1 for Monday to 7 for Sunday. */
export const WEEKDAYS = [1, 2, 3, 4, 5, 6, 7] as const;

/** A window and nothing else: without the time it does not keep free and the bound it has not. */
function windowOf(window: BookingWindow): BookingWindow {
  const { weekday, start, end } = window;
  const { bufferBeforeMinutes, bufferAfterMinutes, maxBookingsPerDay } = window;
  return {
    weekday,
    start,
    end,
    ...(bufferBeforeMinutes ? { bufferBeforeMinutes } : {}),
    ...(bufferAfterMinutes ? { bufferAfterMinutes } : {}),
    ...(maxBookingsPerDay === undefined ? {} : { maxBookingsPerDay }),
  };
}

/**
 * The settings of a page and nothing else of it: what a change sends, which the
 * server refuses with any other member (its identifier, its token).
 */
export function settingsOf(page: BookingPageSettings): BookingPageSettings {
  const { title, description, timeZone, windows, slotMinutes, daysAhead, enabled } = page;
  return {
    title,
    description,
    timeZone,
    windows: windows.map(windowOf),
    slotMinutes,
    daysAhead,
    enabled,
  };
}

const CLOCK = /^([01]\d|2[0-3]):[0-5]\d$/;
const END_CLOCK = /^(?:([01]\d|2[0-3]):[0-5]\d|24:00)$/;

/** Whether each window is a day of the week and ends after it starts, and there are not too many. */
export function windowsHold(windows: readonly BookingWindow[]): boolean {
  return (
    windows.length <= BOOKING_LIMITS.windows &&
    windows.every(
      ({ weekday, start, end }) =>
        weekday >= 1 && weekday <= 7 && CLOCK.test(start) && END_CLOCK.test(end) && start < end,
    )
  );
}

/** The slots by the day they start on in `timeZone`, the days and slots in order. */
export function slotsByDay(
  slots: readonly OpenSlot[],
  timeZone: string,
): { day: CalendarDate; slots: OpenSlot[] }[] {
  const days: { day: CalendarDate; slots: OpenSlot[] }[] = [];
  for (const slot of [...slots].sort((a, b) => a.start - b.start)) {
    const day = dateOfInstant(slot.start, timeZone);
    const last = days.at(-1);
    if (last?.day === day) last.slots.push(slot);
    else days.push({ day, slots: [slot] });
  }
  return days;
}

/** Why a slot was not booked, as its guest is told; `stale` where the page is to be read again. */
export function guestProblem(error: unknown): { said: string; stale: boolean } {
  if (!isBackendError(error)) return { said: m.book_failed(), stale: false };
  if (error.status === 409 && error.reason === 'slot_taken') {
    return { said: m.book_taken(), stale: true };
  }
  if (error.reason === 'slot_not_offered') return { said: m.book_gone(), stale: true };
  if (error.status === 404) return { said: m.book_missing(), stale: true };
  if (error.status === 429) return { said: m.book_too_many(), stale: false };
  if (error.status === 400) return { said: m.book_refused(), stale: false };
  return { said: m.book_failed(), stale: false };
}

/** The zones to choose from: those the browser knows, with UTC and `chosen`, each once, in order. */
export function zoneChoices(...chosen: string[]): string[] {
  return [...new Set([...knownZones(), 'UTC', ...chosen])].filter(Boolean).sort();
}

/**
 * `timeZone` with how far it is from UTC at `instant`, as `Asia/Seoul (GMT+9)`: a zone
 * whose clocks change is another at another time. Its name alone where this browser does
 * not know it.
 */
export function zoneText(timeZone: string, instant: number, locale: string): string {
  try {
    const parts = new Intl.DateTimeFormat(locale, { timeZone, timeZoneName: 'shortOffset' });
    const offset = parts.formatToParts(instant).find(({ type }) => type === 'timeZoneName');
    return offset ? `${timeZone} (${offset.value})` : timeZone;
  } catch {
    return timeZone;
  }
}

/** Whether this browser can tell the time in `timeZone`, one the server knows. */
export function isKnownZone(timeZone: string): boolean {
  try {
    return new Intl.DateTimeFormat('en', { timeZone }).format(0) !== '';
  } catch {
    return false;
  }
}

/** The zones this browser knows by name; none where it cannot list them. */
function knownZones(): string[] {
  try {
    return Intl.supportedValuesOf('timeZone');
  } catch {
    return [];
  }
}
