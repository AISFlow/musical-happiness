/**
 * A trip's budget against what was spent, whole and by the day. Every sum is the
 * settlement's own, in minor units of the home currency: nothing is converted here, and
 * what the settlement leaves out (`unmappedCurrencies`) is not in these sums either.
 */
import { addDays, daysBetween, parseCalendarDate, type CalendarDate } from './dates.ts';
import { categoryShares, type CategoryShare } from './trip-expense-summary.ts';
import type {
  TripCategoryTotal,
  TripDayExpenseTotal,
  TripExpense,
  TripExpenseCategory,
  TripSettlementSummary,
} from './trip-wire.ts';

export interface BudgetUse {
  budgetMinor: number;
  spentMinor: number;
  /** What is left; below 0 when over the budget. */
  leftMinor: number;
  /** The part of the budget spent, in percent: over 100 when over it. */
  percent: number;
}

/** How much of the budget is spent; undefined for a trip without one. */
export function budgetUse(
  settlement: Pick<
    TripSettlementSummary,
    'budgetHomeMinor' | 'remainingBudgetHomeMinor' | 'totalHomeMinor'
  >,
): BudgetUse | undefined {
  const { budgetHomeMinor: budget, totalHomeMinor: spent } = settlement;
  if (budget === undefined || budget === null) return undefined;
  // Of a budget of nothing, nothing spent is none of it and anything is all of it.
  const percent = budget > 0 ? (spent / budget) * 100 : spent > 0 ? 100 : 0;
  return {
    budgetMinor: budget,
    spentMinor: spent,
    leftMinor: settlement.remainingBudgetHomeMinor ?? budget - spent,
    percent,
  };
}

/** A day of the strip of what each day cost. */
export interface DaySpend {
  day: string;
  spentMinor: number;
  /** Its bar's part of the strip's height, 0 to 1. */
  part: number;
  /** More than a day's part of the budget. */
  over: boolean;
  /** Paid before or after the trip: no day of it, and not in its pace. */
  outside: boolean;
  /**
   * Whether `spentMinor` is what it cost: not where all its expenses are without a rate, nor
   * where the sums are behind an expense just written.
   */
  cost: 'known' | 'unconverted' | 'behind';
}

export interface DailyPace {
  /** How many days the trip has, as far as is known; 0 while it is not. */
  tripDays: number;
  /** A day's part of the budget; undefined without a budget or dates. */
  targetMinor: number | undefined;
  /** The height of that part in the strip, 0 to 1. */
  targetPart: number;
  /** The days of the trip begun, and those ahead with expenses already. */
  activeDays: number;
  /** What those days cost a day; undefined before any. */
  averageMinor: number | undefined;
  /** What was paid on days that are none of the trip's. */
  outsideMinor: number;
  days: DaySpend[];
}

/** The most days the strip has one by one; of a longer trip, only those with expenses. */
export const MAX_STRIP_DAYS = 62;

export interface PaceInput {
  startDate?: string | null | undefined;
  endDate?: string | null | undefined;
  /** The dates of the trip's day notes, which are its days where it has no dates of its own. */
  noteDays: readonly (string | null | undefined)[];
  today: string;
  budgetMinor?: number | null | undefined;
  totalsByDay: readonly TripDayExpenseTotal[];
  /** The expenses as they are listed, those in no sum too. */
  expenses?: readonly Pick<TripExpense, 'expenseDate' | 'currency'>[];
  /** The currencies whose expenses were not all converted. */
  unmappedCurrencies?: readonly string[];
}

/**
 * The first and the last day of the trip: its own dates, else the first and last that it and
 * its notes name. One day named alone is no trip of one day: how long it goes on is not known.
 * Without an end of its own a trip goes on to the last day paid for.
 */
function tripSpan(input: PaceInput): [CalendarDate, CalendarDate] | undefined {
  const dates = (all: readonly (string | null | undefined)[]): CalendarDate[] =>
    all.flatMap((day) => (day ? (parseCalendarDate(day) ?? []) : [])).sort();
  const own = dates([input.startDate, input.endDate]);
  const all = own.length === 2 ? own : dates([...own, ...input.noteDays]);
  const [first, last] = [all[0], all.at(-1)];
  if (!first || !last || (own.length < 2 && first === last)) return undefined;
  if (input.endDate) return [first, last];
  const paid = [...input.totalsByDay.map((one) => one.dayDate), ...listedDays(input)];
  return [first, dates([last, ...paid]).at(-1) ?? last];
}

const listedDays = ({ expenses = [] }: PaceInput): string[] =>
  expenses.map((one) => one.expenseDate);

/** Whether what `day`, which is in no sum, cost is to be converted yet, or only to be added up. */
function costOf(day: string, { expenses = [], unmappedCurrencies = [] }: PaceInput) {
  const own = expenses.filter((one) => one.expenseDate === day);
  if (own.length === 0) return 'known';
  return own.every((one) => unmappedCurrencies.includes(one.currency)) ? 'unconverted' : 'behind';
}

/** What the trip costs a day, against a day's part of its budget. */
export function dailyPace(input: PaceInput): DailyPace {
  const span = tripSpan(input);
  const within = (day: string): boolean => span !== undefined && day >= span[0] && day <= span[1];
  const tripDays = span ? daysBetween(span[0], span[1]) + 1 : 0;
  const spent = new Map(input.totalsByDay.map((one) => [one.dayDate, one.homeMinor]));
  const budget = input.budgetMinor ?? undefined;
  const target = budget !== undefined && tripDays > 0 ? budget / tripDays : undefined;

  const paidDays = [...spent.keys()].filter(within);
  // The days begun, and those ahead already paid for: a day ahead without an expense would
  // make each day look cheaper than it was.
  const until = span && (input.today > span[1] ? span[1] : parseCalendarDate(input.today));
  const begun = span && until && until >= span[0] ? daysBetween(span[0], until) + 1 : 0;
  const activeDays = begun + paidDays.filter((day) => day > input.today).length;
  const onTrip = paidDays.reduce((sum, day) => sum + (spent.get(day) ?? 0), 0);
  const whole = [...spent.values()].reduce((sum, one) => sum + one, 0);

  const everyDay =
    span && tripDays <= MAX_STRIP_DAYS
      ? Array.from({ length: tripDays }, (_, at) => addDays(span[0], at))
      : [];
  const days = [...new Set<string>([...everyDay, ...spent.keys(), ...listedDays(input)])].sort();
  const tallest = Math.max(1, target ?? 0, ...spent.values());
  return {
    tripDays,
    targetMinor: target === undefined ? undefined : Math.floor(target),
    targetPart: (target ?? 0) / tallest,
    activeDays,
    averageMinor: activeDays > 0 ? Math.round(onTrip / activeDays) : undefined,
    outsideMinor: span ? whole - onTrip : 0,
    days: days.map((day) => {
      const spentMinor = spent.get(day) ?? 0;
      const outside = span !== undefined && !within(day);
      return {
        day,
        spentMinor,
        part: spentMinor / tallest,
        over: !outside && target !== undefined && spentMinor > target,
        outside,
        cost: spent.has(day) ? 'known' : costOf(day, input),
      };
    }),
  };
}

/** A kind of expense with how many there are of it. */
export interface CategoryBucket extends CategoryShare {
  count: number;
}

/** Every kind: those spent on from the most to the least, then the rest as `kinds` has them. */
export function categoryBuckets(
  kinds: readonly TripExpenseCategory[],
  totals: readonly TripCategoryTotal[],
  expenses: readonly Pick<TripExpense, 'category'>[],
): CategoryBucket[] {
  const spent = categoryShares(totals);
  const rest = kinds
    .filter((kind) => !spent.some((one) => one.category === kind))
    .map((category) => ({ category, homeMinor: 0, share: 0 }));
  return [...spent, ...rest].map((one) => ({
    ...one,
    count: expenses.filter((expense) => expense.category === one.category).length,
  }));
}
