/**
 * A trip's expenses as its money pane lists them: the day a new one starts on,
 * the ones a filter leaves (its kind, who paid, the currency, its day, words of it),
 * what those come to in the currencies they were paid in, and each kind's part
 * of the whole. The sums in the home currency are the settlement's own
 * (`TripSettlementSummary`): nothing is converted here.
 */
import { foldCase } from './text.ts';
import type {
  TripCategoryTotal,
  TripExpense,
  TripExpenseCategory,
  TripSettlementSummary,
  TripTraveler,
} from './trip-wire.ts';

/** What a new expense's day is chosen from; every date is `YYYY-MM-DD`. */
export interface ExpenseDayChoice {
  /** The day of the day note open on the screen; none for the overview or the Plan B. */
  openDay: string | null | undefined;
  /** The reader's today. */
  today: string;
  startDate: string | null | undefined;
  endDate: string | null | undefined;
  /** The trip's first day; empty where it has no dates. */
  firstDay: string;
}

/**
 * The day a new expense starts on: the open day note's, else today while the
 * trip is under way (both of its dates known, and today within them), else the
 * trip's first day.
 */
export function newExpenseDay(choice: ExpenseDayChoice): string {
  const { openDay, today, startDate, endDate, firstDay } = choice;
  if (openDay) return openDay;
  if (startDate && endDate && startDate <= today && today <= endDate) return today;
  return firstDay;
}

/** What the list of expenses is narrowed to; an empty field narrows nothing. */
export interface ExpenseFilter {
  category: TripExpenseCategory | '';
  /** The id of the traveler who paid. */
  payer: string;
  currency: string;
  /** The day it was paid on, `YYYY-MM-DD`. */
  day: string;
  query: string;
}

export const NO_EXPENSE_FILTER: ExpenseFilter = {
  category: '',
  payer: '',
  currency: '',
  day: '',
  query: '',
};

/** The currencies the expenses were paid in, in the order of their codes. */
export function expenseCurrencies(expenses: readonly TripExpense[]): string[] {
  return [...new Set(expenses.map((expense) => expense.currency.toUpperCase()))].sort();
}

/**
 * The filter without what is no longer there to choose: a kind, a currency or a day
 * whose last expense was deleted, a traveler who was taken off the trip. Its
 * control is gone from the page, and it would hide every expense for no reason
 * the reader can see. One currency alone is no choice either.
 */
export function standingFilter(
  filter: ExpenseFilter,
  expenses: readonly TripExpense[],
  travelers: readonly TripTraveler[],
): ExpenseFilter {
  const currencies = expenseCurrencies(expenses);
  return {
    category: expenses.some((one) => one.category === filter.category) ? filter.category : '',
    payer: travelers.some((one) => one.id === filter.payer) ? filter.payer : '',
    currency: currencies.length > 1 && currencies.includes(filter.currency) ? filter.currency : '',
    day: expenses.some((one) => one.expenseDate === filter.day) ? filter.day : '',
    query: filter.query,
  };
}

/** Whether two filters are of the same choices. */
export function sameFilter(a: ExpenseFilter, b: ExpenseFilter): boolean {
  return (
    a.category === b.category &&
    a.payer === b.payer &&
    a.currency === b.currency &&
    a.day === b.day &&
    a.query === b.query
  );
}

/** Whether the filter narrows anything. */
export function isFiltering(filter: ExpenseFilter): boolean {
  return Boolean(
    filter.category || filter.payer || filter.currency || filter.day || filter.query.trim(),
  );
}

/** The expenses the filter leaves: the words are looked for in the title, the memo and the payer's name. */
export function filterExpenses(
  expenses: readonly TripExpense[],
  filter: ExpenseFilter,
  travelers: readonly TripTraveler[],
): TripExpense[] {
  const words = foldCase(filter.query.trim());
  const names = new Map(travelers.map((one) => [one.id, one.name]));
  return expenses.filter((expense) => {
    if (filter.category && expense.category !== filter.category) return false;
    if (filter.payer && expense.paidByTravelerId !== filter.payer) return false;
    if (filter.currency && expense.currency.toUpperCase() !== filter.currency) return false;
    if (filter.day && expense.expenseDate !== filter.day) return false;
    if (!words) return true;
    const payer = names.get(expense.paidByTravelerId ?? '') ?? '';
    return [expense.title, expense.notes, payer].some((text) => foldCase(text).includes(words));
  });
}

/** What the expenses come to in each currency, in minor units, in the order of the codes. */
export function sumsByCurrency(
  expenses: readonly TripExpense[],
): { currency: string; amountMinor: number }[] {
  return expenseCurrencies(expenses).map((currency) => ({
    currency,
    amountMinor: expenses.reduce(
      (sum, one) => (one.currency.toUpperCase() === currency ? sum + one.amountMinor : sum),
      0,
    ),
  }));
}

/**
 * How much of a currency's expenses the sums in the home currency hold: all of
 * them; none, as it has no rate; or, with a rate saved, `some`, as an amount
 * that comes to more than the settlement counts with is left out.
 */
export function convertedPart(
  currency: string,
  settlement: Pick<TripSettlementSummary, 'unmappedCurrencies'>,
  rates: Readonly<Record<string, number>>,
): 'all' | 'some' | 'none' {
  if (!settlement.unmappedCurrencies.includes(currency)) return 'all';
  return Object.hasOwn(rates, currency) ? 'some' : 'none';
}

/** Whether the settlement leaves expenses out, so that even who pays whom may still change. */
export function isPartialSettlement(
  settlement: Pick<TripSettlementSummary, 'unmappedCurrencies' | 'unassignedExpenseIds'>,
): boolean {
  return settlement.unmappedCurrencies.length > 0 || settlement.unassignedExpenseIds.length > 0;
}

/** A kind's sum in the home currency and its part of the whole, 0 to 1. */
export interface CategoryShare extends TripCategoryTotal {
  share: number;
}

/** The kinds from the most spent on to the least, each with its part of the whole. */
export function categoryShares(totals: readonly TripCategoryTotal[]): CategoryShare[] {
  const whole = totals.reduce((sum, one) => sum + one.homeMinor, 0);
  return [...totals]
    .sort(
      (a, b) =>
        b.homeMinor - a.homeMinor ||
        (a.category < b.category ? -1 : a.category > b.category ? 1 : 0),
    )
    .map((one) => ({ ...one, share: whole > 0 ? one.homeMinor / whole : 0 }));
}

/** A part of the whole as a percentage for `locale`: `61.2%`. */
export function formatShare(share: number, locale: string): string {
  return new Intl.NumberFormat(locale, {
    style: 'percent',
    maximumFractionDigits: 1,
  }).format(share);
}
