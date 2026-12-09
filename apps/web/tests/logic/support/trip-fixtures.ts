/** Synthetic trip rows for the trip logic tests: every name, place and code here is made up. */
import type { TripExpense, TripTraveler } from '../../../src/lib/logic/trip-wire.ts';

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
