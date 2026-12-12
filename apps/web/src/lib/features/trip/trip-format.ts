/**
 * Words and marks of the trip screens: durations, distances, the means of
 * getting somewhere, the map of the notes' places, and what a trip shown
 * carries whether it is the reader's (`TripSnapshot`) or read by its link.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { daysBetween, parseCalendarDate } from '$lib/logic/dates.ts';
import { rebasedRates } from '$lib/logic/trip-settle.ts';
import type {
  SharedTripSnapshot,
  TripDaySummary,
  TripExpenseCategory,
  TripGeoStatus,
  TripNote,
  TripNotePlace,
  TripSettings,
  TripSettingsUpdate,
  TripSettlementSummary,
  TripSnapshot,
  TripTransitMode,
} from '$lib/state/trip-types.ts';

/** The pane a narrow screen shows: the notes, the map, or the money. */
export type TripTabName = 'notes' | 'map' | 'money';

/** A trip on the screen: the reader's own, or one read by its link (no map service, maybe no sums). */
export type TripShown = Omit<TripSnapshot, 'geoStatus' | 'settlement'> & {
  geoStatus?: TripGeoStatus | undefined;
  settlement?: TripSettlementSummary | null | undefined;
};

export function shownOf(snapshot: TripSnapshot | SharedTripSnapshot): TripShown {
  return snapshot;
}

/** `2시간 15분`, `35분`, `3시간`. */
export function duration(minutes: number): string {
  const whole = Math.max(0, Math.round(minutes));
  const hours = Math.floor(whole / 60);
  const rest = whole % 60;
  if (hours === 0) return m.trip_minutes({ minutes: rest });
  if (rest === 0) return m.trip_hours({ hours });
  return m.trip_hours_minutes({ hours, minutes: rest });
}

/** `42 km`, `1.4 km` under ten. */
export function km(distance: number): string {
  return `${distance < 10 ? String(Math.round(distance * 10) / 10) : String(Math.round(distance))} km`;
}

export const MODE_MARK: Record<TripTransitMode, string> = {
  drive: '🚗',
  walk: '🚶',
  transit: '🚆',
  flight: '✈️',
  ferry: '⛴️',
  none: '·',
};

export function modeName(mode: TripTransitMode): string {
  switch (mode) {
    case 'drive':
      return m.trip_mode_drive();
    case 'walk':
      return m.trip_mode_walk();
    case 'transit':
      return m.trip_mode_transit();
    case 'flight':
      return m.trip_mode_flight();
    case 'ferry':
      return m.trip_mode_ferry();
    case 'none':
      return m.trip_mode_none();
  }
}

/** ①…⑳ for 1…20, the number itself past them. */
export function circled(number: number): string {
  return number >= 1 && number <= 20 ? String.fromCodePoint(0x2460 + number - 1) : String(number);
}

/**
 * What a note is called: its title, or for a day without one which day of the
 * trip it is, in the reader's language (`Day 3`, `3일차`). That is counted from
 * the trip's first day when both have a date, else by its place among the days.
 */
export function noteName(
  note: TripNote,
  notes: readonly TripNote[],
  startDate: string | null | undefined,
): string {
  if (note.title) return note.title;
  if (note.sectionKind !== 'day') return m.trip_untitled_note();
  const start = startDate ? parseCalendarDate(startDate) : undefined;
  const date = note.dayDate ? parseCalendarDate(note.dayDate) : undefined;
  const fromStart = start && date ? daysBetween(start, date) + 1 : 0;
  if (fromStart >= 1) return m.trip_day_name({ day: fromStart });
  const place = notes
    .filter((one) => one.sectionKind === 'day')
    .findIndex((one) => one.id === note.id);
  return place >= 0 ? m.trip_day_name({ day: place + 1 }) : m.trip_untitled_note();
}

/** `5/1` of `2027-05-01`. */
export function shortDate(day: string): string {
  return `${String(Number(day.slice(5, 7)))}/${String(Number(day.slice(8, 10)))}`;
}

/** A mark on the route map other than a stop: a lodging, a place of Plan B. */
export interface MapMark {
  id: string;
  lat: number;
  lng: number;
  title: string;
}

/**
 * What of a row's form differs from the row as the form was opened with it: a
 * change sends only that, so what someone else changed meanwhile in a field
 * left alone here is kept. A field absent from the row is as one set to null.
 */
export function changedFields<T extends object>(draft: T, opened: object | undefined): Partial<T> {
  const before = (opened ?? {}) as Record<string, unknown>;
  const same = (a: unknown, b: unknown): boolean =>
    (a ?? null) === (b ?? null) ||
    (typeof a === 'object' && a !== null && JSON.stringify(a) === JSON.stringify(b));
  return Object.fromEntries(
    Object.entries(draft).filter(([key, value]) => !same(value, before[key])),
  ) as Partial<T>;
}

/**
 * What a save of a trip's settings sends: what is `written` that differs from what was
 * `opened`, so that what another changed meanwhile stays. A new home currency carries the
 * rates over to it as they are `now` (`rebasedRates`), and the budget as written, in the
 * new currency, even where its number of minor units is the same (`100` KRW and `100`
 * JPY): the server refuses a new home currency of a trip with a budget that leaves the
 * budget out.
 */
export function settingsToSave(
  written: TripSettingsUpdate,
  opened: TripSettingsUpdate,
  now: Pick<TripSettings, 'homeCurrency' | 'exchangeRates'>,
): TripSettingsUpdate {
  const changes = changedFields(written, opened);
  if (changes.homeCurrency) {
    changes.exchangeRates = rebasedRates(now.exchangeRates, now.homeCurrency, changes.homeCurrency);
    changes.budgetHomeMinor = written.budgetHomeMinor ?? null;
  }
  return changes;
}

/** A place of a day on the map, in its day's order, with the leg that comes to it. */
export interface MapStop {
  id: string;
  lat: number;
  lng: number;
  /** What the legs are drawn within: the note of the day. */
  dayDate: string;
  title: string;
  routePolyline?: string | null;
  distanceKm?: number | null;
  transitMinutes?: number | null;
  transitMode: TripTransitMode;
}

/** The map of a trip's notes: each day's places, numbered, and the others as marks. */
export interface PlacesMap {
  stops: MapStop[];
  numbers: Map<string, number>;
  /** The places of the overview: where to stay, where to arrive. */
  lodgings: MapMark[];
  planB: MapMark[];
}

/** The id a place is known by on the map: its note and its number there. */
export const placeKey = (place: Pick<TripNotePlace, 'noteId' | 'ordinal'>): string =>
  `${place.noteId}:${String(place.ordinal)}`;

/** The places of the notes as the map draws them; `noteId` given, that day's alone beside the others' marks. */
export function placesMap(
  places: readonly TripNotePlace[],
  days: readonly TripDaySummary[],
  noteId?: string,
): PlacesMap {
  // One note's map: its own places, with the lodgings and the places in reserve beside them.
  const shown = noteId
    ? places.filter((place) => place.sectionKind !== 'day' || place.noteId === noteId)
    : places;
  const legs = new Map(
    days.flatMap((day) => day.legs.map((leg) => [`${day.noteId}:${String(leg.toOrdinal)}`, leg])),
  );
  const map: PlacesMap = { stops: [], numbers: new Map(), lodgings: [], planB: [] };
  for (const place of shown) {
    const id = placeKey(place);
    const mark = { id, lat: place.lat, lng: place.lng, title: place.label };
    if (place.sectionKind === 'overview') map.lodgings.push({ ...mark, id: `lodging:${id}` });
    else if (place.sectionKind === 'plan_b') map.planB.push({ ...mark, id: `planb:${id}` });
    else {
      const leg = legs.get(id);
      map.stops.push({
        ...mark,
        dayDate: place.noteId,
        distanceKm: leg?.distanceKm ?? null,
        transitMinutes: leg?.minutes ?? null,
        transitMode: leg?.mode ?? 'none',
      });
      map.numbers.set(id, place.ordinal);
    }
  }
  return map;
}

export const EXPENSE_CATEGORIES: readonly TripExpenseCategory[] = [
  'lodging',
  'transport',
  'food',
  'tickets',
  'shopping',
  'insurance',
  'other',
];

export function categoryName(category: TripExpenseCategory): string {
  switch (category) {
    case 'lodging':
      return m.trip_cat_lodging();
    case 'transport':
      return m.trip_cat_transport();
    case 'food':
      return m.trip_cat_food();
    case 'tickets':
      return m.trip_cat_tickets();
    case 'shopping':
      return m.trip_cat_shopping();
    case 'insurance':
      return m.trip_cat_insurance();
    case 'other':
      return m.trip_cat_other();
  }
}
