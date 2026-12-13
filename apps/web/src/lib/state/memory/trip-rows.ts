/**
 * The rows of a trip in memory, made from what the screens send as the server
 * makes them: each list's defaults, its patches (an absent field kept, `null`
 * clearing the fields that may be empty) and the snapshot with its computed
 * fields: the places and days of its notes (`logic/trip-places.ts`) and the
 * settlement with what is left of the budget (`logic/trip-settle.ts`).
 */
import { tripPlaces } from '../../logic/trip-places.ts';
import { computeSettlement } from '../../logic/trip-settle.ts';
import type { Container } from '../../logic/wire.ts';
import type {
  TripGeoStatus,
  TripListName,
  TripLists,
  TripNote,
  TripSettings,
  TripSnapshot,
} from '../trip-types.ts';

import { fail } from './refuse.ts';

export interface MemoryTripData {
  settings: TripSettings;
  travelers: TripLists['travelers']['row'][];
  expenses: TripLists['expenses']['row'][];
}

/**
 * A copy of a trip's travelers and expenses for its copy (`duplicate_trip`), under
 * the new trip; into someone's own space, with the map service off until its owner
 * turns it on. Its notes are copied as its pages are.
 */
export function copiedTrip(
  data: MemoryTripData,
  containerId: string,
  personal: boolean,
): MemoryTripData {
  const copy = structuredClone(data);
  copy.settings.containerId = containerId;
  if (personal) copy.settings.allowExternalGeo = false;
  for (const row of [...copy.travelers, ...copy.expenses]) row.containerId = containerId;
  return copy;
}

export function emptyTrip(
  containerId: string,
  now: number,
  personal: boolean,
  dates: { startDate?: string | undefined; endDate?: string | undefined } = {},
): MemoryTripData {
  return {
    settings: {
      containerId,
      homeCurrency: 'KRW',
      defaultTripCurrency: 'USD',
      exchangeRates: {},
      allowExternalGeo: !personal,
      shareHideExpenses: false,
      shareHideSensitiveNotes: true,
      startDate: dates.startDate ?? null,
      endDate: dates.endDate ?? null,
      budgetHomeMinor: null,
      updatedAt: now,
    },
    travelers: [],
    expenses: [],
  };
}

/** Fields a `null` in a patch clears; elsewhere `null` leaves the field as it is. */
const CLEARABLE = new Set([
  'budgetHomeMinor',
  'paidByTravelerId',
  'activeFrom',
  'activeUntil',
  'userId',
  'startDate',
  'endDate',
]);

const DATE = /^\d{4}-\d\d-\d\d$/;

/** Refuses what the server refuses of a row's text and dates (400). */
function check(row: Record<string, unknown>): void {
  for (const key of ['expenseDate', 'activeFrom', 'activeUntil', 'startDate', 'endDate']) {
    const value = row[key];
    if (typeof value === 'string' && !DATE.test(value))
      fail(400, `${key} must be YYYY-MM-DD`, { field: key });
  }
  if (
    typeof row.startDate === 'string' &&
    typeof row.endDate === 'string' &&
    row.endDate < row.startDate
  ) {
    fail(400, 'endDate must be on or after startDate', { field: 'endDate' });
  }
  for (const key of ['title', 'name']) {
    if (key in row && typeof row[key] === 'string' && row[key].trim() === '') {
      fail(400, `${key} is required`, { field: key });
    }
  }
}

/** Applies a patch to a row, as the server's `nullable_patch` reads it. */
export function patched<T extends object>(row: T, patch: object): T {
  const next: Record<string, unknown> = { ...(row as Record<string, unknown>) };
  for (const [key, value] of Object.entries(patch)) {
    if (value === undefined) continue;
    if (value === null || (value === '' && (key === 'startDate' || key === 'endDate'))) {
      if (CLEARABLE.has(key)) next[key] = null;
      continue;
    }
    next[key] = value;
  }
  check(next);
  return next as unknown as T;
}

const LIST_DEFAULTS: Record<TripListName, Record<string, unknown>> = {
  travelers: { role: '' },
  expenses: {
    category: 'other',
    splitMode: 'all_active_on_date',
    notes: '',
    fileIds: [],
    splits: [],
  },
};

/** A new row of `list` from its draft: the defaults, the draft, and the next place in order. */
export function newRow<L extends TripListName>(
  list: L,
  draft: TripLists[L]['draft'],
  rows: readonly object[],
  ids: { id: string; containerId: string; now: number },
): TripLists[L]['row'] {
  const last = Math.max(0, ...rows.map((row) => (row as { sortOrder?: number }).sortOrder ?? 0));
  const given = draft as unknown as Record<string, unknown>;
  const row: Record<string, unknown> = {
    ...LIST_DEFAULTS[list],
    ...Object.fromEntries(Object.entries(given).filter(([, v]) => v !== undefined)),
    id: ids.id,
    containerId: ids.containerId,
    createdAt: ids.now,
    updatedAt: ids.now,
  };
  if (list === 'travelers')
    row.sortOrder = typeof given.sortOrder === 'number' ? given.sortOrder : last + 10;
  if (list === 'expenses') {
    row.splits = (
      (given.splits as
        { travelerId: string; shareMinor?: number; weight?: number }[] | undefined) ?? []
    ).map((split) => ({
      travelerId: split.travelerId,
      shareMinor: split.shareMinor ?? 0,
      weight: split.weight ?? 1,
    }));
  }
  check(row);
  return row as unknown as TripLists[L]['row'];
}

/** The snapshot of a trip: its notes and rows copied, their places, days and settlement computed. */
export function snapshotOf(
  container: Container,
  trip: MemoryTripData,
  notes: readonly TripNote[],
  geoStatus: TripGeoStatus,
): TripSnapshot {
  const { places, days } = tripPlaces(notes);
  const settlement = computeSettlement(trip.settings, trip.travelers, trip.expenses);
  const budget = trip.settings.budgetHomeMinor ?? null;
  return {
    container: structuredClone(container),
    settings: structuredClone(trip.settings),
    notes: structuredClone([...notes]),
    extractedPlaces: places,
    daySummaries: days,
    travelers: structuredClone([...trip.travelers].sort((a, b) => a.sortOrder - b.sortOrder)),
    expenses: structuredClone(trip.expenses),
    settlement: {
      ...settlement,
      budgetHomeMinor: budget,
      remainingBudgetHomeMinor: budget === null ? null : budget - settlement.totalHomeMinor,
    },
    geoStatus,
    permissions: {
      canEdit: true,
      canComment: true,
      canManageProperties: true,
      canManageVisibility: true,
      canManageRoles: true,
      canDelete: true,
      canShare: true,
      canManageOthersComments: true,
    },
  };
}
