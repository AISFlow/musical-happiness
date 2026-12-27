/** The calendar file of a trip as it is on the screen, its days named in the reader's language. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { tripIcs } from '$lib/logic/trip-ics.ts';
import { tripTimeline } from '$lib/logic/trip-timeline.ts';

import { noteName, type TripShown } from './trip-format.ts';

/** The file made at `now`; undefined where nothing of the trip has a date. */
export function tripCalendar(trip: TripShown, now: number): string | undefined {
  const { container, settings, notes, extractedPlaces, daySummaries } = trip;
  return tripIcs(
    {
      tripId: container.id,
      title: container.title || m.trip_untitled(),
      startDate: settings.startDate,
      endDate: settings.endDate,
      days: tripTimeline(extractedPlaces, daySummaries),
      nameOf: (noteId) => {
        const note = notes.find((one) => one.id === noteId);
        return note ? noteName(note, notes, settings.startDate) : '';
      },
    },
    now,
  );
}
