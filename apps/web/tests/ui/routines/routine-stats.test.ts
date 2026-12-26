/** What the days of a routine add up to, on its card and in the CSV file of them. */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { logged, routineCsv } from '$lib/features/routines/routine-csv.ts';
import { bestDayRun, completionRate } from '$lib/features/routines/routine-view.ts';
import RoutineCard from '$lib/features/routines/RoutineCard.svelte';
import { RoutinesStore } from '$lib/features/routines/routines.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { addDays } from '$lib/logic/routine-days.ts';
import type { RoutineView } from '$lib/state/routine-types.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

const TODAY = '2026-12-08';
const LONG_AGO = '2025-01-01';

function routine(change: Partial<RoutineView> = {}): RoutineView {
  return {
    id: 'r1',
    workspaceId: 'w1',
    title: 'Run',
    icon: '',
    color: 'green',
    kind: 'check',
    unit: '',
    targetValue: 1,
    targetDaysPerWeek: 7,
    sortOrder: 0,
    createdAt: Date.UTC(2025, 0, 1),
    updatedAt: 1,
    canEdit: true,
    logs: [],
    todayLog: null,
    currentWeeklyStreak: 0,
    bestWeeklyStreak: 0,
    thisWeekDone: 0,
    team: { participants: 0, checkedInToday: 0 },
    ...change,
  };
}

/** A log of `value` on each of the days so many before today. */
const logs = (ago: number[], value = 1) =>
  ago.map((days) => ({ date: addDays(TODAY, -days), value, note: '' }));

const range = (from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, at) => from + at);

describe('the longest run of days', () => {
  it('is the most days in a row, wherever it was and in any order', () => {
    expect(bestDayRun(routine(), TODAY)).toBe(0);
    expect(bestDayRun(routine({ logs: logs([0, 1, 20, 22, 21, 23, 40]) }), TODAY)).toBe(4);
  });

  it('goes over the end of a month and a year', () => {
    const days = ['2025-12-30', '2025-12-31', '2026-01-01', '2026-02-28', '2026-03-01'];
    const view = routine({ logs: days.map((date) => ({ date, value: 1, note: '' })) });
    expect(bestDayRun(view, TODAY)).toBe(3);
  });

  it('is broken by a day short of its target, and counts no day to come', () => {
    const view = routine({
      kind: 'metric',
      targetValue: 30,
      logs: [...logs([4, 3, 1, 0], 30), ...logs([2], 29), ...logs([-1, -2], 30)],
    });
    expect(bestDayRun(view, TODAY)).toBe(2);
  });
});

describe('the rate of the last 30 days', () => {
  it('is all of it where every day asked for was done, and never more', () => {
    expect(completionRate(routine({ logs: logs(range(0, 40)) }), TODAY, LONG_AGO)).toBe(100);
    const daily = routine({ targetDaysPerWeek: 3, logs: logs(range(0, 29)) });
    expect(completionRate(daily, TODAY, LONG_AGO)).toBe(100);
  });

  it('is of the days a week asked for, not of every day', () => {
    // 15 of the 30 days, at 5 days a week: 15 / (30 × 5 / 7) = 70%.
    const view = routine({ targetDaysPerWeek: 5, logs: logs(range(0, 14)) });
    expect(completionRate(view, TODAY, LONG_AGO)).toBe(70);
  });

  it('looks back 30 days, today among them, and no further', () => {
    const done = logs([0]);
    const inside = routine({ logs: [...done, ...logs([29])] });
    const outside = routine({ logs: [...done, ...logs([30])] });
    expect(completionRate(inside, TODAY, LONG_AGO)).toBe(7);
    expect(completionRate(outside, TODAY, LONG_AGO)).toBe(3);
  });

  it('does not hold today against the reader until it is done', () => {
    const made = addDays(TODAY, -4);
    expect(completionRate(routine({ logs: logs(range(1, 4)) }), TODAY, made)).toBe(100);
    expect(completionRate(routine({ logs: logs(range(0, 3)) }), TODAY, made)).toBe(80);
  });

  it('counts a new routine from its first day, and one filled in before from there', () => {
    expect(completionRate(routine(), TODAY, TODAY)).toBeUndefined();
    expect(completionRate(routine(), TODAY, addDays(TODAY, -3))).toBe(0);
    expect(completionRate(routine({ logs: logs([4]) }), TODAY, TODAY)).toBe(25);
  });
});

describe('the card', () => {
  function show(view: RoutineView) {
    const { workspace, world } = setup();
    render(RoutineCard, {
      store: new RoutinesStore(workspace, world.workspace.id),
      routine: view,
      today: TODAY,
      locale: 'en',
      timeZone: 'Asia/Seoul',
      onEdit: vi.fn(),
      onPickDay: vi.fn(),
    });
  }

  it('says the best run and the rate beside the streak', () => {
    show(routine({ targetDaysPerWeek: 5, logs: logs(range(0, 14)) }));
    expect(screen.getByTestId('routine-best-run')).toHaveTextContent(
      m.routine_best_run({ count: 15 }),
    );
    expect(screen.getByTestId('routine-rate')).toHaveTextContent(m.routine_rate({ percent: 70 }));
  });

  it('counts a routine from the day it was made on the clock of the reader', () => {
    // 16:00 on the 7th in UTC is the 8th, today, in Seoul: no day has passed yet.
    show(routine({ createdAt: Date.UTC(2026, 11, 7, 16) }));
    expect(screen.queryByTestId('routine-best-run')).toBeNull();
    expect(screen.queryByTestId('routine-rate')).toBeNull();
  });
});

describe('the CSV file of the days', () => {
  it('has a row for each day, the first day first, safe to open in a spreadsheet', () => {
    const run = routine({ logs: [{ date: '2026-12-02', value: 1, note: '=1+1' }] });
    const read = routine({
      id: 'r2',
      title: '@Read "it"',
      kind: 'metric',
      unit: 'min',
      targetValue: 30,
      logs: [
        { date: '2026-12-01', value: 35.5, note: '' },
        { date: '2026-12-02', value: 10, note: '-tired' },
      ],
    });
    const text = routineCsv({ routines: [run, read] });
    expect(text.startsWith('\uFEFF')).toBe(true);
    expect(text.split('\r\n').slice(1, 4)).toEqual([
      '"2026-12-01","\'@Read ""it""",35.5,"min",30,1,',
      '"2026-12-02","Run",1,,1,1,"\'=1+1"',
      '"2026-12-02","\'@Read ""it""",10,"min",30,0,"\'-tired"',
    ]);
  });

  it('is offered once a day is logged', () => {
    expect(logged({ routines: [routine()] })).toBe(false);
    expect(logged({ routines: [routine(), routine({ logs: logs([3]) })] })).toBe(true);
  });
});
