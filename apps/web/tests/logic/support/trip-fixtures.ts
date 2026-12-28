/** Synthetic trip rows for the trip logic tests: every name, place and code here is made up. */
import type {
  TripDaySummary,
  TripExpense,
  TripNotePlace,
  TripTraveler,
} from '../../../src/lib/logic/trip-wire.ts';

export function traveler(
  fields: Partial<TripTraveler> & Pick<TripTraveler, 'id' | 'name'>,
): TripTraveler {
  return { containerId: 'trip-1', createdAt: 0, updatedAt: 0, role: '', sortOrder: 10, ...fields };
}

export function expense(
  fields: Partial<TripExpense> & Pick<TripExpense, 'id' | 'amountMinor' | 'currency'>,
): TripExpense {
  return {
    category: 'food',
    containerId: 'trip-1',
    createdAt: 0,
    updatedAt: 0,
    expenseDate: '2031-05-01',
    fileIds: [],
    notes: '',
    splitMode: 'all_active_on_date',
    splits: [],
    title: `Expense ${fields.id}`,
    ...fields,
  };
}

/** A place a day's note names; at 1, 2 unless `fields` say where. */
export function notePlace(
  noteId: string,
  ordinal: number,
  fields: Partial<TripNotePlace> = {},
): TripNotePlace {
  return {
    noteId,
    ordinal,
    sectionKind: 'day',
    label: `Place ${String(ordinal)}`,
    lat: 1,
    lng: 2,
    line: ordinal - 1,
    source: 'decimal_coords',
    ...fields,
  };
}

/** The summary of a day of `places`, its own a leg apart as its note has them. */
export function daySummaryOf(
  noteId: string,
  places: readonly TripNotePlace[],
  dayDate?: string,
): TripDaySummary {
  const own = places.filter((place) => place.noteId === noteId);
  const legs = own.slice(1).map((place, at) => ({
    fromOrdinal: own[at]?.ordinal ?? 0,
    toOrdinal: place.ordinal,
    distanceKm: 1,
    minutes: 10,
    mode: 'walk' as const,
  }));
  return {
    noteId,
    dayDate: dayDate ?? null,
    distanceKm: legs.length,
    minutes: legs.length * 10,
    legs,
    placeCount: own.length,
  };
}
