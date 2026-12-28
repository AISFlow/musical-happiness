/** A made-up trip on the screen, for the tests of its panes: every name and amount is invented. */
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { computeSettlement } from '$lib/logic/trip-settle.ts';
import type { TripExpense, TripNote, TripTraveler } from '$lib/state/trip-types.ts';

import { expense, traveler } from '../../logic/support/trip-fixtures.ts';

export function tripNote(
  id: string,
  sectionKind: TripNote['sectionKind'],
  fields: Partial<TripNote> = {},
): TripNote {
  return {
    id,
    tripId: 'trip-1',
    title: id,
    sectionKind,
    dayDate: null,
    order: id,
    body: null,
    tasksDone: 0,
    tasksTotal: 0,
    createdBy: 'u1',
    modifiedBy: 'u1',
    createdAt: 1,
    updatedAt: 1,
    ...fields,
  };
}

export const TRAVELERS: TripTraveler[] = [
  traveler({ id: 'ari', name: 'Ari', sortOrder: 10 }),
  traveler({ id: 'bom', name: 'Bom', sortOrder: 20 }),
];

export const EXPENSES: TripExpense[] = [
  expense({
    id: 'inn',
    title: 'Example Inn',
    amountMinor: 200_000,
    currency: 'KRW',
    category: 'lodging',
    paidByTravelerId: 'ari',
  }),
  expense({
    id: 'soup',
    title: 'Soup',
    notes: 'window seat',
    amountMinor: 1_250,
    currency: 'USD',
    expenseDate: '2031-05-02',
    paidByTravelerId: 'bom',
  }),
  expense({
    id: 'fuel',
    title: 'Fuel',
    amountMinor: 60_000,
    currency: 'KRW',
    category: 'transport',
    expenseDate: '2031-05-02',
    paidByTravelerId: 'ari',
  }),
];

/** A trip of 1–5 May 2031: an overview, two days and a Plan B; `USD` at 1,600 won. */
export function shownTrip(fields: Partial<TripShown> = {}): TripShown {
  const settings: TripShown['settings'] = {
    containerId: 'trip-1',
    allowExternalGeo: false,
    homeCurrency: 'KRW',
    defaultTripCurrency: 'KRW',
    exchangeRates: { USD: 1_600 },
    shareHideExpenses: false,
    shareHideSensitiveNotes: false,
    startDate: '2031-05-01',
    endDate: '2031-05-05',
    updatedAt: 1,
    ...fields.settings,
  };
  const travelers = fields.travelers ?? TRAVELERS;
  const expenses = fields.expenses ?? EXPENSES;
  const settlement = computeSettlement(settings, travelers, expenses);
  const budgetHomeMinor = settings.budgetHomeMinor ?? null;
  return {
    container: {
      id: 'trip-1',
      workspaceId: 'ws-1',
      kind: 'trip',
      title: 'Coast Trip',
      icon: '',
      description: '',
      isTemplate: false,
      visibility: 'private',
      minimumRole: 'viewer',
      createdBy: 'u1',
      modifiedBy: 'u1',
      showDescription: false,
      templateVersion: 0,
      createdAt: 1,
      updatedAt: 1,
      cardProperties: [],
      properties: {},
    },
    notes: [
      tripNote('overview', 'overview'),
      tripNote('first', 'day', { dayDate: '2031-05-01' }),
      tripNote('second', 'day', { dayDate: '2031-05-02' }),
      tripNote('reserve', 'plan_b'),
    ],
    extractedPlaces: [],
    daySummaries: [],
    settlement: {
      ...settlement,
      budgetHomeMinor,
      remainingBudgetHomeMinor:
        budgetHomeMinor === null ? null : budgetHomeMinor - settlement.totalHomeMinor,
    },
    ...fields,
    settings,
    travelers,
    expenses,
  };
}
