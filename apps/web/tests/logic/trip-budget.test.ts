/** A trip's budget against what was spent, whole, by the day and by kind. */
import { describe, expect, it } from 'vitest';

import {
  budgetUse,
  categoryBuckets,
  dailyPace,
  MAX_STRIP_DAYS,
  type PaceInput,
} from '../../src/lib/logic/trip-budget.ts';

describe('how much of the budget is spent', () => {
  it.each([
    ['part of it', 200, 50, 150, { leftMinor: 150, percent: 25 }],
    ['more than it', 200, 300, -100, { leftMinor: -100, percent: 150 }],
    ['nothing of nothing', 0, 0, 0, { leftMinor: 0, percent: 0 }],
    ['anything of nothing', 0, 5, -5, { leftMinor: -5, percent: 100 }],
  ])('%s', (_what, budgetHomeMinor, totalHomeMinor, remainingBudgetHomeMinor, expected) => {
    expect(budgetUse({ budgetHomeMinor, totalHomeMinor, remainingBudgetHomeMinor })).toMatchObject(
      expected,
    );
  });

  it('is not told without a budget', () => {
    expect(budgetUse({ budgetHomeMinor: null, totalHomeMinor: 5 })).toBeUndefined();
  });
});

describe('the pace of a trip', () => {
  const spent = (days: Record<string, number>): PaceInput['totalsByDay'] =>
    Object.entries(days).map(([dayDate, homeMinor]) => ({
      dayDate,
      homeMinor,
      activeTravelerCount: 1,
    }));
  const trip: PaceInput = {
    startDate: '2031-05-01',
    endDate: '2031-05-04',
    noteDays: [],
    today: '2031-05-02',
    budgetMinor: 400,
    totalsByDay: spent({ '2031-05-01': 150, '2031-05-02': 100 }),
  };

  it.each([
    ['under way: the days begun', {}, [4, 2, 125, 100]],
    ['today without an expense counts too', { today: '2031-05-03' }, [4, 3, 83, 100]],
    ['over: every day', { today: '2031-06-01' }, [4, 4, 63, 100]],
    ['ahead: only the days paid for', { today: '2031-04-01' }, [4, 2, 125, 100]],
    ['ahead with nothing paid', { today: '2031-04-01', totalsByDay: [] }, [4, 0, undefined, 100]],
    [
      'without dates of its own: those of its notes',
      { startDate: null, endDate: null, noteDays: ['2031-05-02', null, '2031-05-01'] },
      [2, 2, 125, 200],
    ],
    ['without any date', { startDate: null, endDate: null }, [0, 0, undefined, undefined]],
    [
      'of one day known alone',
      { endDate: null, noteDays: ['2031-05-01'] },
      [0, 0, undefined, undefined],
    ],
    [
      'gone on after the last day known, its end open',
      { endDate: null, noteDays: ['2031-04-30'], today: '2031-05-09' },
      [3, 3, 83, 133],
    ],
  ] as [string, Partial<PaceInput>, (number | undefined)[]][])('%s', (_what, given, expected) => {
    const pace = dailyPace({ ...trip, ...given });
    expect([pace.tripDays, pace.activeDays, pace.averageMinor, pace.targetMinor]).toEqual(expected);
    expect([pace.outsideMinor, pace.days.some((one) => one.outside)]).toEqual([0, false]);
  });

  it('marks each day over its part of the budget, and one outside the trip apart', () => {
    const outside = { '2031-04-20': 200, '2031-05-20': 10 };
    const totalsByDay = spent({ ...outside, '2031-05-01': 101, '2031-05-02': 100 });
    const pace = dailyPace({ ...trip, totalsByDay });
    expect(pace).toMatchObject({ targetMinor: 100, targetPart: 0.5, outsideMinor: 210 });
    expect(pace.averageMinor).toBe(101);
    expect(pace.days.map((one) => [one.day, one.part, one.over, one.outside])).toEqual([
      ['2031-04-20', 1, false, true],
      ['2031-05-01', 0.505, true, false],
      ['2031-05-02', 0.5, false, false],
      ['2031-05-03', 0, false, false],
      ['2031-05-04', 0, false, false],
      ['2031-05-20', 0.05, false, true],
    ]);
  });

  it('has only the days with expenses of a trip too long to show day by day', () => {
    const expenses = [
      ['2031-05-02', 'EUR'],
      ['2031-07-01', 'EUR'],
      ['2031-07-02', 'KRW'],
    ].map(([expenseDate = '', currency = '']) => ({ expenseDate, currency }));
    const unmappedCurrencies = ['EUR'];
    const long = dailyPace({ ...trip, endDate: '2031-12-31', expenses, unmappedCurrencies });
    expect(long.tripDays).toBeGreaterThan(MAX_STRIP_DAYS);
    // The last two are in no sum: one has no rate, the other was written after the sums.
    expect(long.days.map((one) => [one.day, one.cost])).toEqual([
      ['2031-05-01', 'known'],
      ['2031-05-02', 'known'],
      ['2031-07-01', 'unconverted'],
      ['2031-07-02', 'behind'],
    ]);
  });
});

it('every kind of expense is there: those spent on first, and how many of each', () => {
  const buckets = categoryBuckets(
    ['lodging', 'food', 'tickets', 'other'],
    [
      { category: 'food', homeMinor: 30 },
      { category: 'tickets', homeMinor: 90 },
    ],
    // One in a currency without a rate is in no sum, and still there to be looked at.
    [{ category: 'food' }, { category: 'food' }, { category: 'tickets' }, { category: 'other' }],
  );
  expect(buckets.map((one) => [one.category, one.share, one.count])).toEqual([
    ['tickets', 0.75, 1],
    ['food', 0.25, 2],
    ['lodging', 0, 0],
    ['other', 0, 1],
  ]);
});
