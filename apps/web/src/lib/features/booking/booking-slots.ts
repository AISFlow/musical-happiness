/**
 * What booking pages of office hours need besides their calls: the settings a
 * new page starts with, whether its weekly hours hold together, its slots by
 * the day they fall on for the reader, and what a refusal tells.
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

/** A new page: weekday afternoons in the host's zone, half an hour a slot, two weeks ahead, offered. */
export function newPageSettings(timeZone: string): BookingPageSettings {
  return {
    title: m.booking_default_title(),
    description: '',
    timeZone,
    windows: [1, 2, 3, 4, 5].map((weekday) => ({ weekday, start: '14:00', end: '16:00' })),
    slotMinutes: 30,
    daysAhead: 14,
    enabled: true,
  };
}

/**
 * The settings of a page and nothing else of it: what a change sends, which the
 * server refuses with any other member (its identifier, its token).
 */
export function settingsOf(page: BookingPageSettings): BookingPageSettings {
  const { title, description, timeZone, windows, slotMinutes, daysAhead, enabled } = page;
  const copied = windows.map(({ weekday, start, end }) => ({ weekday, start, end }));
  return { title, description, timeZone, windows: copied, slotMinutes, daysAhead, enabled };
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

/** What a host is told when a change of a page is refused. */
export function hostProblem(error: unknown): string {
  if (!isBackendError(error)) return m.booking_failed();
  if (error.reason === 'public_links_off' || error.reason === 'sharing_disabled') {
    return m.booking_public_off();
  }
  const places = error.errors.flatMap(({ pointer }) =>
    pointer ? [pointer.replace(/^\//, '').split('/')[0] ?? ''] : [],
  );
  return places.length > 0
    ? m.booking_refused_at({ places: [...new Set(places)].join(', ') })
    : m.booking_failed();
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
export function zoneChoices(chosen: string): string[] {
  return [...new Set([...knownZones(), 'UTC', chosen])].filter(Boolean).sort();
}

/** The zones this browser knows by name; none where it cannot list them. */
function knownZones(): string[] {
  try {
    return Intl.supportedValuesOf('timeZone');
  } catch {
    return [];
  }
}
