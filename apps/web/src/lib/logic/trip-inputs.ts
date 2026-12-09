/**
 * What is sent to the server to make or change a part of a trip (`NewTrip*`,
 * `Trip*Patch` and the like of the contract). In a patch an absent field is
 * left as it is and `null` clears it.
 */
import type { TripExpenseCategory, TripExpenseSplitMode, TripSectionKind } from './trip-wire.ts';

/** A note to add: its section (`day` when left out), day, and the note it goes after. */
export interface NewTripNote {
  /** The note it goes right after: empty for the first place, left out for the last. */
  after?: string | null;
  dayDate?: string | null;
  sectionKind?: TripSectionKind | null;
  title?: string;
}

/** A change of a note: its title, section, day or place; its body only with `readAt`. */
export interface TripNotePatch {
  after?: string | null;
  body?: Record<string, unknown> | null;
  dayDate?: string | null;
  readAt?: number | null;
  sectionKind?: TripSectionKind | null;
  title?: string | null;
}

export interface NewTripTraveler {
  activeFrom?: string | null;
  activeUntil?: string | null;
  name: string;
  role?: string;
  sortOrder?: number;
  userId?: string | null;
}

export interface TripTravelerPatch {
  activeFrom?: string | null;
  activeUntil?: string | null;
  name?: string | null;
  role?: string | null;
  sortOrder?: number | null;
  userId?: string | null;
}

export interface NewTripExpense {
  amountMinor: number;
  category?: TripExpenseCategory;
  currency: string;
  expenseDate: string;
  fileIds?: string[];
  notes?: string;
  paidByTravelerId?: string | null;
  splitMode?: TripExpenseSplitMode;
  splits?: TripExpenseSplitInput[];
  title: string;
}

export interface TripExpensePatch {
  amountMinor?: number | null;
  category?: TripExpenseCategory | null;
  currency?: string | null;
  expenseDate?: string | null;
  fileIds?: string[] | null;
  notes?: string | null;
  paidByTravelerId?: string | null;
  splitMode?: TripExpenseSplitMode | null;
  splits?: TripExpenseSplitInput[] | null;
  title?: string | null;
}

export interface TripExpenseSplitInput {
  shareMinor?: number;
  travelerId: string;
  weight?: number;
}

export interface TripSettingsUpdate {
  allowExternalGeo?: boolean | null;
  budgetHomeMinor?: number | null;
  defaultTripCurrency?: string | null;
  endDate?: string | null;
  exchangeRates?: Record<string, number> | null;
  homeCurrency?: string | null;
  shareHideExpenses?: boolean | null;
  shareHideSensitiveNotes?: boolean | null;
  startDate?: string | null;
}

/** What a workbook wrote: its notes and their lines, travelers and expenses. */
export interface TripImportCounts {
  expenses: number;
  lines: number;
  notes: number;
  travelers: number;
}
