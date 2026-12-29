/** The pace of a goal by its days and its progress, and where its check-ins say it is going. */
import { describe, expect, it } from 'vitest';

import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { forecastOf, paceCounts, paceOf, type GoalPace } from '$lib/logic/goal-forecast.ts';
import type { Goal, GoalView } from '$lib/logic/goal-wire.ts';

const day = (text: string) => text as CalendarDate;
/** Ten days, of which five had gone by as the 6th began. */
const TEN = { startDate: '2026-12-01', dueDate: '2026-12-10' };
const SIXTH = day('2026-12-06');

function view(progressPercent: number, goal: Partial<Goal> = TEN): GoalView {
  const whole = { status: 'on_track', archivedAt: null, startDate: null, dueDate: null, ...goal };
  return { progressPercent, goal: whole } as GoalView;
}

function pace(progress: number, goal: Partial<Goal> = TEN, today = SIXTH): GoalPace {
  const found = paceOf(view(progress, goal), today);
  if (!found) throw new Error('the goal has no pace');
  return found;
}

describe('the pace of a goal', () => {
  it.each<[string, number, Partial<Goal>, string, string]>([
    ['as far as its days', 50, TEN, SIXTH, 'on_track'],
    ['ten points short', 40, TEN, SIXTH, 'on_track'],
    ['eleven points short', 39, TEN, SIXTH, 'at_risk'],
    ['twenty-five points short', 25, TEN, SIXTH, 'at_risk'],
    ['more than that', 24, TEN, SIXTH, 'behind'],
    ['before its first day', 0, TEN, '2026-11-20', 'on_track'],
    ['on its due day', 95, TEN, '2026-12-10', 'on_track'],
    ['past due, nearly done', 99, TEN, '2026-12-11', 'behind'],
    ['past due and done', 100, TEN, '2026-12-11', 'completed'],
    ['said to be achieved', 60, { ...TEN, status: 'achieved' }, SIXTH, 'completed'],
    ['of one day', 0, { startDate: SIXTH, dueDate: SIXTH }, SIXTH, 'on_track'],
    ['without a start', 10, { dueDate: '2026-12-10' }, SIXTH, 'no_window'],
    ['due before it starts', 10, { startDate: '2026-12-10', dueDate: SIXTH }, SIXTH, 'no_window'],
    ['with a day that is none', 10, { ...TEN, dueDate: '2026-02-30' }, SIXTH, 'no_window'],
  ])('%s', (_name, progress, goal, today, state) => {
    expect(pace(progress, goal, day(today)).state).toBe(state);
  });

  it('is none for a goal nobody works on', () => {
    expect(paceOf(view(10, { ...TEN, archivedAt: 1 }), SIXTH)).toBeUndefined();
    expect(paceOf(view(10, { ...TEN, status: 'dropped' }), SIXTH)).toBeUndefined();
  });

  it('counts the days left with today, and is of the day it is for the reader', () => {
    expect(pace(0).window).toEqual({ due: '2026-12-10', elapsed: 50, daysLeft: 5 });
    // Noon on the 10th in Los Angeles is the 11th in Seoul: past due there alone.
    const noon = Date.UTC(2026, 11, 10, 20);
    const at = (zone: string) => pace(95, TEN, dateOfInstant(noon, zone));
    expect(at('America/Los_Angeles')).toMatchObject({ state: 'on_track', window: { daysLeft: 1 } });
    expect(at('Asia/Seoul')).toMatchObject({ state: 'behind', window: { daysLeft: 0 } });
  });

  it('is counted by state, those nobody is at too', () => {
    expect(paceCounts([pace(50), pace(50), pace(0)])).toEqual({
      on_track: 2,
      at_risk: 0,
      behind: 1,
      completed: 0,
      no_window: 0,
    });
  });
});

describe('the forecast of a goal', () => {
  const DAYS = { startDate: '2026-11-01', dueDate: '2026-12-31' };
  const TODAY = day('2026-12-11');
  const reader = { today: TODAY, timeZone: 'UTC' };
  /** Check-ins so many days before today, at noon in UTC, each with its progress. */
  const history = (...points: [ago: number, progressPercent: number][]) =>
    points.map(([ago, progressPercent]) => ({
      postedAt: Date.UTC(2026, 11, 11 - ago, 12),
      progressPercent,
      status: 'on_track' as const,
    }));
  const forecast = (progress: number, ...points: [number, number][]) =>
    forecastOf(pace(progress, DAYS, TODAY), history(...points), reader);

  it.each<[string, [number, number][], number | undefined, string | undefined]>([
    ['no check-in', [], undefined, undefined],
    ['one', [[7, 40]], undefined, undefined],
    // prettier-ignore
    ['two within days of each other', [[3, 40], [0, 60]], undefined, undefined],
    // prettier-ignore
    ['two a week apart', [[7, 40], [0, 60]], 20, '2026-12-25'],
    // prettier-ignore
    ['only older than six weeks', [[60, 10], [50, 60]], undefined, undefined],
    // prettier-ignore
    ['one that is too old beside two', [[60, 59], [14, 40], [0, 60]], 10, '2027-01-08'],
    // prettier-ignore
    ['no progress between them', [[7, 60], [0, 60]], 0, undefined],
    // prettier-ignore
    ['progress lost', [[7, 80], [0, 60]], -20, undefined],
    // prettier-ignore
    ['next to none, for years to come', [[42, 59.99], [0, 60]], 0.0017, undefined],
  ])('of %s', (_name, points, velocity, finish) => {
    const found = forecast(60, ...points);
    if (velocity === undefined) expect(found.velocity).toBeUndefined();
    else expect(found.velocity).toBeCloseTo(velocity, 4);
    expect(found.finish).toBe(finish);
  });

  it('asks for what is left over the weeks left, and in the last week for all of it', () => {
    // The 11th to the 31st: three weeks.
    expect(forecast(40).required).toBeCloseTo(20);
    const required = (dueDate: string) =>
      forecastOf(pace(40, { ...DAYS, dueDate }, TODAY), [], reader).required;
    expect(required('2026-12-12')).toBe(60);
    expect(required('2026-12-10')).toBeUndefined();
    expect(forecastOf(pace(40, {}, TODAY), [], reader).required).toBeUndefined();
  });

  it('counts the days between check-ins on the clock of the reader', () => {
    const points = [
      { postedAt: Date.UTC(2026, 11, 1, 16), progressPercent: 0, status: 'on_track' as const },
      { postedAt: Date.UTC(2026, 11, 5, 14), progressPercent: 20, status: 'on_track' as const },
    ];
    const velocity = (timeZone: string) =>
      forecastOf(pace(20, DAYS, TODAY), points, { today: TODAY, timeZone }).velocity;
    expect(velocity('UTC')).toBeCloseTo(35);
    // From the 2nd to the 5th in Seoul: too few days to tell.
    expect(velocity('Asia/Seoul')).toBeUndefined();
  });
});
