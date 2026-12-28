import { describe, expect, it } from 'vitest';

import {
  categoryShares,
  filterExpenses,
  formatShare,
  newExpenseDay,
  NO_EXPENSE_FILTER,
  standingFilter,
  sumsByCurrency,
  type ExpenseDayChoice,
  type ExpenseFilter,
} from '../../src/lib/logic/trip-expense-summary.ts';
import { computeSettlement } from '../../src/lib/logic/trip-settle.ts';

import { expense, traveler } from './support/trip-fixtures.ts';

describe('the day a new expense starts on', () => {
  const trip: ExpenseDayChoice = {
    openDay: undefined,
    today: '2031-05-04',
    startDate: '2031-05-01',
    endDate: '2031-05-10',
    firstDay: '2031-05-01',
  };

  it('is the open day note’s, before today', () => {
    expect(newExpenseDay({ ...trip, openDay: '2031-05-07' })).toBe('2031-05-07');
  });

  it('is today while the trip is under way, its first and last days with it', () => {
    expect(newExpenseDay(trip)).toBe('2031-05-04');
    expect(newExpenseDay({ ...trip, openDay: null, today: '2031-05-01' })).toBe('2031-05-01');
    expect(newExpenseDay({ ...trip, today: '2031-05-10' })).toBe('2031-05-10');
  });

  it('is the first day before the trip, after it, and where it has no end', () => {
    expect(newExpenseDay({ ...trip, today: '2031-04-30' })).toBe('2031-05-01');
    expect(newExpenseDay({ ...trip, today: '2031-05-11' })).toBe('2031-05-01');
    expect(newExpenseDay({ ...trip, endDate: null })).toBe('2031-05-01');
    expect(newExpenseDay({ ...trip, startDate: null, endDate: null, firstDay: '' })).toBe('');
  });
});

const TRAVELERS = [traveler({ id: 'ari', name: 'Ari' }), traveler({ id: 'bom', name: '봄이' })];
const EXPENSES = [
  expense({ id: 'inn', amountMinor: 200_000, currency: 'KRW', category: 'lodging', title: 'Inn' }),
  expense({
    id: 'soup',
    amountMinor: 1_250,
    currency: 'USD',
    title: 'Soup',
    notes: 'Ｗｉｎｄｏｗ seat',
    paidByTravelerId: 'ari',
  }),
  expense({
    id: 'fuel',
    amountMinor: 60_000,
    currency: 'krw',
    category: 'transport',
    expenseDate: '2031-05-02',
    title: '주유',
    paidByTravelerId: 'bom',
  }),
];
const left = (part: Partial<ExpenseFilter>): string[] =>
  filterExpenses(EXPENSES, { ...NO_EXPENSE_FILTER, ...part }, TRAVELERS).map((one) => one.id);

describe('filtering expenses', () => {
  it('leaves all without a filter, and those that match every part of one', () => {
    expect(left({})).toEqual(['inn', 'soup', 'fuel']);
    expect(left({ query: '   ' })).toEqual(['inn', 'soup', 'fuel']);
    expect(left({ category: 'food' })).toEqual(['soup']);
    expect(left({ payer: 'bom' })).toEqual(['fuel']);
    expect(left({ day: '2031-05-01' })).toEqual(['inn', 'soup']);
    // A code is one currency however it was written.
    expect(left({ currency: 'KRW' })).toEqual(['inn', 'fuel']);
    expect(left({ currency: 'KRW', payer: 'bom' })).toEqual(['fuel']);
    expect(left({ currency: 'USD', payer: 'bom' })).toEqual([]);
  });

  it('finds words in the title, the memo and the payer’s name, whatever their form', () => {
    expect(left({ query: 'INN' })).toEqual(['inn']);
    expect(left({ query: 'window' })).toEqual(['soup']);
    expect(left({ query: ' 봄이 ' })).toEqual(['fuel']);
    expect(left({ query: '주유'.normalize('NFD') })).toEqual(['fuel']);
    expect(left({ query: 'taxi' })).toEqual([]);
  });

  it('sums each currency apart', () => {
    expect(sumsByCurrency(EXPENSES)).toEqual([
      { currency: 'KRW', amountMinor: 260_000 },
      { currency: 'USD', amountMinor: 1_250 },
    ]);
    expect(sumsByCurrency([])).toEqual([]);
  });

  it('lets go of a choice that is no longer there, and keeps the rest', () => {
    const chosen: ExpenseFilter = {
      category: 'transport',
      payer: 'bom',
      currency: 'USD',
      day: '2031-05-02',
      query: 'x',
    };
    expect(standingFilter(chosen, EXPENSES, TRAVELERS)).toEqual(chosen);
    // The fuel was deleted and its payer taken off; only one currency is left.
    expect(standingFilter(chosen, EXPENSES.slice(1, 2), TRAVELERS.slice(0, 1))).toEqual({
      category: '',
      payer: '',
      currency: '',
      day: '',
      query: 'x',
    });
  });
});

describe('each kind’s part of the whole', () => {
  it('goes from the most spent on to the least, in the home currency', () => {
    const { totalsByCategory } = computeSettlement(
      { homeCurrency: 'KRW', exchangeRates: { USD: 1_600 } },
      TRAVELERS,
      EXPENSES,
    );
    // 200,000 and 60,000 KRW, and 12.50 USD at 1,600.
    expect(categoryShares(totalsByCategory)).toEqual([
      { category: 'lodging', homeMinor: 200_000, share: 200_000 / 280_000 },
      { category: 'transport', homeMinor: 60_000, share: 60_000 / 280_000 },
      { category: 'food', homeMinor: 20_000, share: 20_000 / 280_000 },
    ]);
  });

  it('has kinds of the same sum in the order of their names, however they came', () => {
    const same = (['transport', 'food', 'lodging'] as const).map((category) => ({
      category,
      homeMinor: 500,
    }));
    const order = (totals: typeof same): string[] =>
      categoryShares(totals).map((one) => one.category);
    expect(order(same)).toEqual(['food', 'lodging', 'transport']);
    expect(order(same.toReversed())).toEqual(['food', 'lodging', 'transport']);
  });

  it('is nothing of nothing, not a division by zero', () => {
    expect(categoryShares([{ category: 'food', homeMinor: 0 }])).toEqual([
      { category: 'food', homeMinor: 0, share: 0 },
    ]);
    expect(categoryShares([])).toEqual([]);
  });

  it('is written as a percentage', () => {
    expect(formatShare(200_000 / 280_000, 'en')).toBe('71.4%');
    expect(formatShare(0.5, 'ko')).toBe('50%');
  });
});
