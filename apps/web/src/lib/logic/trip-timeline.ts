/**
 * The days of a trip as a timeline: the days by their dates, and in each its places by
 * their times, with the way from one to the next. A place keeps the number it has in its
 * note, which the map marks it by. The map, the timeline, the passport and the calendar
 * all read the days here, so that they tell of the same stops in the same order.
 */
import type { TripDaySummary, TripLeg, TripNotePlace } from './trip-wire.ts';

/** The id a place is known by on the map and in the timeline: its note and its number there. */
export const placeKey = (place: Pick<TripNotePlace, 'noteId' | 'ordinal'>): string =>
  `${place.noteId}:${String(place.ordinal)}`;

export interface TimelineStop {
  id: string;
  place: TripNotePlace;
  /**
   * The way from the stop before it. None for a day's first, nor where the times put it
   * after another than its note does: that way was not worked out.
   */
  leg?: TripLeg | undefined;
}

export interface TimelineDay {
  noteId: string;
  dayDate: string | undefined;
  stops: TimelineStop[];
  /** The way of the day: of the legs shown alone, where its times leave out some of its note's. */
  distanceKm: number;
  minutes: number;
}

/** `items` by their keys; one without a key stays right after the one it follows. */
function byKey<T>(items: readonly T[], keyOf: (item: T) => string | null | undefined): T[] {
  let last = '';
  const keyed = items.map((item) => {
    last = keyOf(item) ?? last;
    return { item, key: last };
  });
  return keyed.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0)).map(({ item }) => item);
}

/** The days of a trip with their stops; only that of `noteId`, where it is given. */
export function tripTimeline(
  places: readonly TripNotePlace[],
  days: readonly TripDaySummary[],
  noteId?: string,
): TimelineDay[] {
  const shown = noteId === undefined ? days : days.filter((day) => day.noteId === noteId);
  return byKey(shown, (day) => day.dayDate).map((day) => {
    const own = places.filter((place) => place.noteId === day.noteId);
    const legs = new Map(day.legs.map((leg) => [leg.toOrdinal, leg]));
    let before: TripNotePlace | undefined;
    const stops = byKey(own, (place) => place.time).map((place): TimelineStop => {
      const leg = legs.get(place.ordinal);
      const follows = leg !== undefined && leg.fromOrdinal === before?.ordinal;
      before = place;
      return { id: placeKey(place), place, leg: follows ? leg : undefined };
    });
    const shownLegs = stops.flatMap(({ leg }) => leg ?? []);
    const whole = shownLegs.length === day.legs.length;
    const sum = (of: 'distanceKm' | 'minutes'): number =>
      whole ? day[of] : shownLegs.reduce((all, leg) => all + leg[of], 0);
    return {
      noteId: day.noteId,
      dayDate: day.dayDate ?? undefined,
      stops,
      distanceKm: sum('distanceKm'),
      minutes: sum('minutes'),
    };
  });
}

/**
 * A place chosen, found again among `places` as its note is written: by where it is, as its
 * number moves when a place is named before it. Of several there (a hotel in the morning and
 * in the evening), the one with its time and its name, then the one nearest its number.
 */
export function placeAgain(
  places: readonly TripNotePlace[],
  chosen: TripNotePlace,
): TripNotePlace | undefined {
  const changed = (place: TripNotePlace): number =>
    Number((place.time ?? '') !== (chosen.time ?? '')) +
    Number(place.label.trim() !== chosen.label.trim());
  const away = (place: TripNotePlace): number => Math.abs(place.ordinal - chosen.ordinal);
  return places
    .filter(
      (place) =>
        place.noteId === chosen.noteId && place.lat === chosen.lat && place.lng === chosen.lng,
    )
    .sort((a, b) => changed(a) - changed(b) || away(a) - away(b))[0];
}

/** A place's name, or where it is for one without. */
export const placeName = (place: Pick<TripNotePlace, 'label' | 'lat' | 'lng'>): string =>
  place.label.trim() || coordinatesOf(place);

/** `33.45880, 126.94250`: to about a meter. */
export const coordinatesOf = (place: Pick<TripNotePlace, 'lat' | 'lng'>): string =>
  `${place.lat.toFixed(5)}, ${place.lng.toFixed(5)}`;
