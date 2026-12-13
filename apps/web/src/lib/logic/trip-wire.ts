/**
 * The records of a trip as the server's contract has them (`Trip*` schemas of
 * `contracts/openapi.json`): its notes, the places they name and the days those
 * make, its travelers, expenses, settings and settlement. Written out here, in the
 * lowest layer, so that the pure planning code below the stores can use them;
 * `api/trips.ts` checks each against the generated contract, so they cannot drift.
 *
 * Dates are `YYYY-MM-DD` and clocks `HH:MM`: wall-clock text of the place, never
 * instants.
 */
import type { MemberRole } from './container-members.ts';
import type { Container } from './wire.ts';

export type TripTransitMode = 'drive' | 'walk' | 'transit' | 'flight' | 'ferry' | 'none';

export type TripExpenseCategory =
  'lodging' | 'transport' | 'food' | 'tickets' | 'shopping' | 'insurance' | 'other';

export type TripExpenseSplitMode = 'all_active_on_date' | 'equal_selected' | 'exact_amounts';

/** Which part of the trip a note is: what to know before, a day, or what to do instead. */
export type TripSectionKind = 'overview' | 'day' | 'plan_b';

export type GeoKeySource = 'org' | 'operator' | 'none';

export type TripRouteSource = 'google_routes' | 'haversine_estimate';

export type TripLocationSource =
  'google_maps_url' | 'apple_maps_url' | 'decimal_coords' | 'dms_coords';

export interface GeoPoint {
  lat: number;
  lng: number;
}

/** A note of a trip: a page at its top, written together in its room. */
export interface TripNote {
  /** The body as stored (ProseMirror JSON); `null` for none. */
  body: Record<string, unknown> | null;
  createdAt: number;
  createdBy: string;
  dayDate?: string | null;
  id: string;
  modifiedBy: string;
  order: string;
  sectionKind: TripSectionKind;
  tasksDone: number;
  tasksTotal: number;
  title: string;
  tripId: string;
  updatedAt: number;
}

/** A place a note's body names, without the note. */
export interface NotePlace {
  label: string;
  lat: number;
  line: number;
  lng: number;
  ordinal: number;
  source: TripLocationSource;
  time?: string | null;
  url?: string | null;
}

/** A place a note of the trip names, with the note. */
export type TripNotePlace = NotePlace & {
  dayDate?: string | null;
  noteId: string;
  sectionKind: TripSectionKind;
};

/** The offline estimate of the way from one place of a day to the next. */
export interface TripLeg {
  distanceKm: number;
  fromOrdinal: number;
  minutes: number;
  mode: TripTransitMode;
  toOrdinal: number;
}

/** One day of a trip as its note's places make it. */
export interface TripDaySummary {
  dayDate?: string | null;
  distanceKm: number;
  legs: TripLeg[];
  minutes: number;
  noteId: string;
  placeCount: number;
}

export interface TripTraveler {
  activeFrom?: string | null;
  activeUntil?: string | null;
  containerId: string;
  createdAt: number;
  id: string;
  name: string;
  role: string;
  sortOrder: number;
  updatedAt: number;
  userId?: string | null;
}

export interface TripExpense {
  amountMinor: number;
  category: TripExpenseCategory;
  containerId: string;
  createdAt: number;
  currency: string;
  expenseDate: string;
  fileIds: string[];
  id: string;
  notes: string;
  paidByTravelerId?: string | null;
  splitMode: TripExpenseSplitMode;
  splits: TripExpenseSplit[];
  title: string;
  updatedAt: number;
}

export interface TripExpenseSplit {
  shareMinor: number;
  travelerId: string;
  weight: number;
}

export interface TripSettlementSummary {
  budgetHomeMinor?: number | null;
  homeCurrency: string;
  remainingBudgetHomeMinor?: number | null;
  totalHomeMinor: number;
  totalsByCategory: TripCategoryTotal[];
  totalsByCurrency: TripCurrencyTotal[];
  totalsByDay: TripDayExpenseTotal[];
  transfers: TripSettlementTransfer[];
  travelerBalances: TripTravelerBalance[];
  unassignedExpenseIds: string[];
  unassignedHomeMinor: number;
  unmappedCurrencies: string[];
}

export interface TripCurrencyTotal {
  amountMinor: number;
  currency: string;
  homeMinor: number;
}

export interface TripCategoryTotal {
  category: TripExpenseCategory;
  homeMinor: number;
}

export interface TripDayExpenseTotal {
  activeTravelerCount: number;
  dayDate: string;
  homeMinor: number;
}

export interface TripTravelerBalance {
  netHomeMinor: number;
  owedHomeMinor: number;
  paidHomeMinor: number;
  travelerId: string;
  travelerName: string;
}

export interface TripSettlementTransfer {
  amountHomeMinor: number;
  fromTravelerId: string;
  fromTravelerName: string;
  toTravelerId: string;
  toTravelerName: string;
}

export interface TripSettings {
  allowExternalGeo: boolean;
  budgetHomeMinor?: number | null;
  containerId: string;
  defaultTripCurrency: string;
  endDate?: string | null;
  exchangeRates: Record<string, number>;
  homeCurrency: string;
  shareHideExpenses: boolean;
  shareHideSensitiveNotes: boolean;
  startDate?: string | null;
  updatedAt: number;
}

export interface TripGeoStatus {
  effectiveSource: GeoKeySource;
  externalGeoAllowed: boolean;
  operatorKeyAvailable: boolean;
}

export interface TripPermissions {
  canComment: boolean;
  canDelete: boolean;
  canEdit: boolean;
  canManageOthersComments: boolean;
  canManageProperties: boolean;
  canManageRoles: boolean;
  canManageVisibility: boolean;
  canShare: boolean;
}

export interface TripSnapshot {
  container: Container;
  daySummaries: TripDaySummary[];
  expenses: TripExpense[];
  extractedPlaces: TripNotePlace[];
  geoStatus: TripGeoStatus;
  joinPermissions?: TripPermissions;
  joinRole?: Exclude<MemberRole, ''>;
  notes: TripNote[];
  permissions: TripPermissions;
  settings: TripSettings;
  settlement: TripSettlementSummary;
  travelers: TripTraveler[];
}

export interface SharedTripSnapshot {
  container: Container;
  daySummaries: TripDaySummary[];
  expenses: TripExpense[];
  extractedPlaces: TripNotePlace[];
  notes: TripNote[];
  settings: TripSettings;
  settlement?: TripSettlementSummary | null;
  travelers: TripTraveler[];
}

export interface TripParsedLocation {
  label?: string | null;
  lat: number;
  lng: number;
  source: TripLocationSource;
}

export interface TripPlaceCandidate {
  countryCode?: string | null;
  formattedAddress: string;
  googlePlaceId: string;
  ianaTz?: string | null;
  lat: number;
  lng: number;
  openHours?: string | null;
  title: string;
}

export interface TripComputeRouteResponse {
  distanceKm: number;
  routePolyline?: string | null;
  source: TripRouteSource;
  transitMinutes: number;
}
