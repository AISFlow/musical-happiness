/** The last 12 weeks of a routine. Its runs and rates are in `tests/ui/routines/routine-stats.test.ts`. */
import { describe, expect, it } from 'vitest';

import { consistencyOf } from '$lib/logic/routine-consistency.ts';
import { addDays } from '$lib/logic/routine-days.ts';

/** A Tuesday: the 12 weeks to it begin on Monday, 21 September. */
const TODAY = '2026-12-08';
const FIRST = '2026-09-21';
const LONG_AGO = '2025-01-01';

const range = (from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, at) => from + at);
const look = (ago: number[], targetDaysPerWeek = 7, madeOn = LONG_AGO, today = TODAY) =>
  consistencyOf(
    {
      kind: 'check',
      targetValue: 1,
      targetDaysPerWeek,
      logs: ago.map((days) => ({ date: addDays(today, -days), value: 1 })),
    },
    today,
    madeOn,
  );

describe('the last 12 weeks of a routine', () => {
  it('are 12 weeks from Monday, this one the last, each by how much of its days was done', () => {
    // This week 2 days, the one before it 7, and before that 1, 2 and 3 of the 4 asked for.
    const { weeks } = look([0, 1, ...range(2, 8), 9, 16, 17, 23, 24, 25], 4);
    expect(weeks).toHaveLength(12);
    expect([weeks[0]?.monday, weeks.at(-1)?.monday]).toEqual([FIRST, '2026-12-07']);
    expect(weeks.slice(-6).map(({ done, level }) => [done, level])).toEqual([
      [0, 0],
      [3, 3],
      [2, 2],
      [1, 1],
      [7, 4],
      [2, 2],
    ]);
  });

  it('begin on the same Monday on every day of a week, over the end of a year', () => {
    for (const ago of range(0, 6)) {
      const { weeks } = look([], 7, LONG_AGO, addDays('2027-01-10', -ago));
      expect(weeks.at(-1)?.monday).toBe('2027-01-04');
      expect(weeks[0]?.monday).toBe('2026-10-19');
    }
  });

  it('hold nothing against the reader from before the routine began, nor today until it is done', () => {
    const made = addDays(TODAY, -8);
    const { weeks, weekdays, rate } = look(range(1, 8), 7, made);
    expect(weeks.filter(({ before }) => before)).toHaveLength(10);
    expect(rate).toBe(100);
    expect(weekdays.map(({ days }) => days)).toEqual([2, 1, 1, 1, 1, 1, 1]);
    expect(weekdays.every(({ done, days }) => done === days)).toBe(true);
    expect(look([], 7, TODAY)).toMatchObject({ rate: undefined, run: 0, best: 0 });
  });

  it('tell the days of the week that slip', () => {
    // Every Monday of the twelve weeks but this one's, and every other Friday.
    const mondays = range(1, 11).map((week) => 1 + 7 * week);
    const fridays = range(0, 5).map((at) => 4 + 14 * at);
    const { weekdays } = look([...mondays, ...fridays], 2);
    expect(weekdays[0]).toEqual({ done: 11, days: 12 });
    expect(weekdays[4]).toEqual({ done: 6, days: 11 });
    expect(weekdays[1]).toEqual({ done: 0, days: 11 });
  });

  it.each([
    ['up to today', [0, 1, 2], 3, 3],
    ['up to yesterday, while today is open', [1, 2], 2, 2],
    ['none once a day is missed', [2, 3, 4], 0, 3],
    ['one longer than these weeks, whole', range(0, 119), 120, 120],
    ['none of a longer one from before them', [...range(100, 130), 5, 6], 0, 2],
  ])('count the run of days: %s', (_name, ago, run, best) => {
    expect(look(ago)).toMatchObject({ run, best });
  });
});
