/** What the days of a routine add up to, on its card and in the CSV file of them. */
import { cleanup, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { logged, routineCsv } from '$lib/features/routines/routine-csv.ts';
import RoutineCard from '$lib/features/routines/RoutineCard.svelte';
import { RoutinesStore } from '$lib/features/routines/routines.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { bestDayRun, completionRate } from '$lib/logic/routine-consistency.ts';
import { addDays, isoWeekday } from '$lib/logic/routine-days.ts';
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
  /** The days before `TODAY`, a Tuesday, that fall on `weekdays` (0 for Monday), up to `most` back. */
  const on = (weekdays: number[], most = 40) =>
    range(0, most).filter((ago) => weekdays.includes(isoWeekday(addDays(TODAY, -ago))));
  const rate = (change: Partial<RoutineView>, today = TODAY, madeOn = LONG_AGO) =>
    completionRate(routine(change), today, madeOn);

  it.each([
    ['Monday to Friday', 5, [0, 1, 2, 3, 4]],
    ['Friday to Sunday', 3, [4, 5, 6]],
    ['Sunday', 1, [6]],
    ['every day', 7, [0, 1, 2, 3, 4, 5, 6]],
  ])('is all of it on every day of the week for %s, kept every week', (_name, target, weekdays) => {
    const kept = logs(on(weekdays, 60));
    for (const ago of range(0, 13)) {
      const today = addDays(TODAY, -ago);
      expect(rate({ targetDaysPerWeek: target, logs: kept }, today), today).toBe(100);
    }
  });

  it('is not made up for by the days over the target of another week', () => {
    // 9 November to 8 December: four whole weeks, two with no day and two with all seven.
    const twoWeeks = logs([...range(2, 8), ...range(9, 15)]);
    expect(rate({ targetDaysPerWeek: 5, logs: twoWeeks })).toBe(50);
    expect(rate({ targetDaysPerWeek: 3, logs: twoWeeks })).toBe(50);
  });

  it('is of the days a week asked for', () => {
    // The week of 9 November: 2 of 5 days. The three after it: all 5.
    const weekdays = on([0, 1, 2, 3, 4], 22);
    expect(rate({ targetDaysPerWeek: 5, logs: logs([...weekdays, 28, 29]) })).toBe(85);
  });

  it('looks back 30 days, today among them, and no further', () => {
    expect(rate({ logs: logs([0, 29]) })).toBe(7);
    expect(rate({ logs: logs([0, 30]) })).toBe(3);
  });

  it('does not hold today against the reader until it is done', () => {
    const made = addDays(TODAY, -4);
    expect(rate({ logs: logs(range(1, 4)) }, TODAY, made)).toBe(100);
    expect(rate({ logs: logs(range(0, 3)) }, TODAY, made)).toBe(80);
  });

  it('holds what can no longer be made up in this week against the reader, and no more', () => {
    // Asked for six days a week, on a Thursday with Monday and Tuesday missed: one too many.
    const thursday = '2026-12-10';
    const weeks = range(4, 32).map((ago) => ({
      date: addDays(thursday, -ago),
      value: 1,
      note: '',
    }));
    const wednesday = { date: '2026-12-09', value: 1, note: '' };
    const missed = [...weeks, wednesday];
    expect(rate({ targetDaysPerWeek: 5, logs: missed }, thursday)).toBe(100);
    expect(rate({ targetDaysPerWeek: 6, logs: missed }, thursday)).toBeLessThan(100);
  });

  it('counts a new routine from its first day', () => {
    expect(rate({}, TODAY, TODAY)).toBeUndefined();
    expect(rate({}, TODAY, addDays(TODAY, -3))).toBe(0);
  });

  it('counts from the first day filled in before it was made, done or not', () => {
    // Made today, with the five days before it filled in: the 3rd to the 7th.
    const filled = (first: number) => ({
      kind: 'metric' as const,
      targetValue: 30,
      logs: [...logs([1, 3], 30), { date: addDays(TODAY, -5), value: first, note: '' }],
    });
    expect(rate(filled(30), TODAY, TODAY)).toBe(60);
    // A little less on the first day takes that day away, and does not begin the count later.
    expect(rate(filled(29), TODAY, TODAY)).toBe(40);
  });
});

describe('the card', () => {
  function show(view: RoutineView, timeZone = 'Asia/Seoul') {
    const { workspace, world } = setup();
    render(RoutineCard, {
      store: new RoutinesStore(workspace, world.workspace.id),
      routine: view,
      today: TODAY,
      locale: 'en',
      timeZone,
      onEdit: vi.fn(),
      onPickDay: vi.fn(),
    });
  }

  it('says the best run and the rate beside the streak', () => {
    show(routine({ targetDaysPerWeek: 5, logs: logs(range(0, 14)) }));
    expect(screen.getByTestId('routine-best-run')).toHaveTextContent(
      m.routine_best_run({ count: 15 }),
    );
    expect(screen.getByTestId('routine-rate')).toHaveTextContent(m.routine_rate({ percent: 50 }));
  });

  it('has the last 12 weeks: the rate and the runs, the weeks that met it, the weekdays', () => {
    // Every day of the last two weeks and of this one so far, a Tuesday.
    show(routine({ targetDaysPerWeek: 5, logs: logs(range(0, 15)) }));
    const strip = within(screen.getByTestId('routine-consistency'));
    expect(strip.getByTestId('routine-consistency-summary')).toHaveTextContent(
      '18% of target days · 16-day run now · longest 16',
    );
    const name = m.routine_consistency_weeks({ title: 'Run', met: 2 });
    const weeks = within(strip.getByRole('list', { name })).getAllByRole('listitem');
    expect(weeks).toHaveLength(12);
    expect(weeks.at(-1)).toHaveAccessibleName('Week of Dec 7: 2/5 days');
    expect(strip.getByRole('img')).toHaveAccessibleName(/Mon 25%, Tue 25%, Wed 18%.*Sun 18%/);
  });

  it('does not call a day of the week missed that has not come by', () => {
    show(routine({ createdAt: Date.UTC(2026, 11, 6, 3), logs: logs([1]) }));
    const names = [/Sun 0%/, /Mon 100%, Tue –, Wed –/];
    for (const name of names) expect(screen.getByRole('img', { name })).toBeInTheDocument();
  });

  // 11:30 on the 7th in UTC: the 7th in Seoul too, and the 8th, today, on Kiritimati.
  it.each([
    ['UTC', 0],
    ['Asia/Seoul', 0],
    ['Pacific/Kiritimati', undefined],
  ])(
    'counts a routine from the day it was made on the clock of the reader: %s',
    (zone, percent) => {
      show(routine({ createdAt: Date.UTC(2026, 11, 7, 11, 30) }), zone);
      expect(screen.queryByTestId('routine-best-run')).toBeNull();
      const shown = screen.queryByTestId('routine-rate');
      if (percent === undefined) expect(shown).toBeNull();
      else expect(shown).toHaveTextContent(m.routine_rate({ percent }));
    },
  );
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

  it.each([
    ['=1+1', `"'=1+1"`],
    ['+1+1', `"'+1+1"`],
    ['-1+1', `"'-1+1"`],
    ['@SUM(A1)', `"'@SUM(A1)"`],
    ['  =1+1', `"'  =1+1"`],
    ['\t=1+1', `"'\t=1+1"`],
    ['\r=1+1', `"'\r=1+1"`],
    ['\tplain', `"'\tplain"`],
    ['a, "b"\nc', '"a, ""b""\nc"'],
    ['1 = 1', '"1 = 1"'],
  ])('takes %j for text and no formula', (note, cell) => {
    const text = routineCsv({ routines: [routine({ logs: [{ date: TODAY, value: 1, note }] })] });
    expect(text.endsWith(`,1,${cell}\r\n`)).toBe(true);
  });

  it('is offered once a day is logged', () => {
    expect(logged({ routines: [routine()] })).toBe(false);
    expect(logged({ routines: [routine(), routine({ logs: logs([3]) })] })).toBe(true);
  });
});
