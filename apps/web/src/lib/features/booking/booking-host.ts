/**
 * What only the host's side of booking pages names: the settings a new page
 * starts with, and what a refused change of a page tells the host. Apart from
 * `booking-slots.ts`, which a guest's page loads signed out, so that page loads
 * none of these words.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';
import type { BookingPageSettings } from '$lib/state/booking-types.ts';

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
