/**
 * The days of routines on the client, as the server counts them: ISO weeks
 * from Monday, a day done by kind and target, the weekly streak whose week of
 * today counts once met and never breaks the weeks before, the 14 days a
 * member writes, the grass of 53 weeks and its levels, the line of a metric,
 * and a tap shown before the server answers.
 */
import { describe, expect, it } from 'vitest';

import { DayWrites } from '$lib/features/routines/day-writes.ts';
import {
  cleanNote,
  merged,
  reconciled,
  stepOf,
  todayMismatch,
  withDay,
} from '$lib/features/routines/routine-view.ts';
import {
  addDays,
  isDone,
  isWritable,
  isoWeekday,
  mondayOf,
  weeklyStreak,
} from '$lib/logic/routine-days.ts';
import { GRASS_WEEKS, grassCells, grassLevel, sparkline } from '$lib/logic/routine-grass.ts';
import type { RoutineView } from '$lib/state/routine-types.ts';

const TODAY = '2026-12-08'; // a Tuesday

function checked(dates: readonly string[]) {
  return dates.map((date) => ({ date, value: 1 }));
}

describe('routine days', () => {
  it('reads ISO weeks from Monday across months and years', () => {
    expect(isoWeekday('2026-12-07')).toBe(0);
    expect(isoWeekday('2026-12-13')).toBe(6);
    expect(mondayOf(TODAY)).toBe('2026-12-07');
    expect(mondayOf('2027-01-01')).toBe('2026-12-28');
    expect(addDays('2024-02-28', 1)).toBe('2024-02-29');
  });

  it('counts a habit checked and a metric at its target as done', () => {
    expect(isDone('check', 1, 1)).toBe(true);
    expect(isDone('check', 1, 0)).toBe(false);
    expect(isDone('metric', 7, 6.5)).toBe(false);
    expect(isDone('metric', 7, 7)).toBe(true);
  });

  it('lets today and the 13 days before it be written, no other', () => {
    expect(isWritable(TODAY, TODAY)).toBe(true);
    expect(isWritable(addDays(TODAY, -13), TODAY)).toBe(true);
    expect(isWritable(addDays(TODAY, -14), TODAY)).toBe(false);
    expect(isWritable(addDays(TODAY, 1), TODAY)).toBe(false);
  });

  it('keeps the streak through a week in progress and breaks it on a missed week', () => {
    const lastTwo = checked(['2026-11-23', '2026-11-24', '2026-11-30', '2026-12-01']);
    expect(weeklyStreak(lastTwo, TODAY, 'check', 1, 2)).toEqual({
      current: 2,
      best: 2,
      thisWeekDone: 0,
    });
    const met = weeklyStreak([...lastTwo, ...checked(['2026-12-07', TODAY])], TODAY, 'check', 1, 2);
    expect(met).toEqual({ current: 3, best: 3, thisWeekDone: 2 });
    const gap = checked(['2026-11-16', '2026-11-17', '2026-12-07', TODAY]);
    expect(weeklyStreak(gap, TODAY, 'check', 1, 2)).toEqual({
      current: 1,
      best: 1,
      thisWeekDone: 2,
    });
  });

  it('meets a flexible target on any days of the week', () => {
    const days = checked(['2026-11-30', '2026-12-04', '2026-12-06']);
    expect(weeklyStreak(days, TODAY, 'check', 1, 3).current).toBe(1);
    expect(weeklyStreak(days, TODAY, 'check', 1, 4).current).toBe(0);
  });

  it('ignores future dates within the same ISO week', () => {
    expect(weeklyStreak([{ date: '2026-12-09', value: 1 }], TODAY, 'check', 1, 1)).toEqual({
      current: 0,
      best: 0,
      thisWeekDone: 0,
    });
  });
});

describe('routine grass', () => {
  it('lays out 53 weeks ending in the week of today, nothing after today', () => {
    const cells = grassCells(TODAY);
    expect(cells).toHaveLength(GRASS_WEEKS * 7);
    expect(cells[0]).toMatchObject({ date: '2025-12-08', week: 0, weekday: 0 });
    expect(cells.filter((cell) => cell.future).map((cell) => cell.date)).toEqual([
      '2026-12-09',
      '2026-12-10',
      '2026-12-11',
      '2026-12-12',
      '2026-12-13',
    ]);
  });

  it('shades a habit full and a metric by how far it came', () => {
    expect(grassLevel('check', 1, 0)).toBe(0);
    expect(grassLevel('check', 1, 1)).toBe(4);
    expect(grassLevel('metric', 8, 2)).toBe(1);
    expect(grassLevel('metric', 8, 5)).toBe(2);
    expect(grassLevel('metric', 8, 8)).toBe(3);
    expect(grassLevel('metric', 8, 12)).toBe(4);
  });

  it('draws a metric with gaps, its average and its trend', () => {
    const days = [
      { date: addDays(TODAY, -4), value: 5 },
      { date: addDays(TODAY, -3), value: 6 },
      { date: addDays(TODAY, -1), value: 7 },
      { date: TODAY, value: 8 },
    ];
    const line = sparkline(days, TODAY, 30, 7, { width: 300, height: 60, pad: 5 });
    expect(line.logged).toBe(4);
    expect(line.average).toBe(6.5);
    expect(line.trend).toBe('up');
    expect(line.path.match(/M/g)).toHaveLength(2);
    expect(line.last?.x).toBe(295);
    const none = sparkline([], TODAY, 90, 7, { width: 300, height: 60, pad: 5 });
    expect(none).toMatchObject({ path: '', logged: 0, trend: 'flat', last: undefined });
  });
});

describe('a tap before the answer', () => {
  const routine: RoutineView = {
    id: 'r',
    workspaceId: 'w',
    title: 'Run',
    icon: '',
    color: 'green',
    kind: 'check',
    unit: '',
    targetValue: 1,
    targetDaysPerWeek: 1,
    sortOrder: 0,
    createdAt: 0,
    updatedAt: 0,
    canEdit: true,
    logs: [{ date: '2026-11-30', value: 1, note: '' }],
    currentWeeklyStreak: 60,
    bestWeeklyStreak: 60,
    thisWeekDone: 0,
  };

  it('moves a streak longer than the year read by the change alone', () => {
    const tapped = withDay(routine, TODAY, { date: TODAY, value: 1, note: '' }, TODAY);
    expect(tapped.currentWeeklyStreak).toBe(61);
    expect(tapped.bestWeeklyStreak).toBe(61);
    expect(tapped.thisWeekDone).toBe(1);
    expect(tapped.todayLog?.value).toBe(1);
    const back = withDay(tapped, TODAY, undefined, TODAY);
    expect(back.currentWeeklyStreak).toBe(60);
    expect(back.todayLog).toBeNull();
  });

  it("merges the answer's one day into the days read", () => {
    const answer = { ...routine, logs: [{ date: TODAY, value: 1, note: 'ok' }] };
    const view = merged(routine, answer, TODAY);
    expect(view.logs.map((log) => log.date)).toEqual(['2026-11-30', TODAY]);
  });

  it('steps a metric finely for a small target', () => {
    expect([stepOf(1), stepOf(7), stepOf(50), stepOf(10_000)]).toEqual([0.5, 1, 5, 1000]);
  });

  it('sends the writes of a routine in order and tracks pending days separately', async () => {
    const writes = new DayWrites<string>();
    const sent: string[] = [];
    let release: () => void = () => undefined;
    const first = writes.run(
      'r1',
      'yesterday',
      () => {
        sent.push('yesterday');
        return new Promise<void>((resolve) => {
          release = resolve;
        });
      },
      'r1 yesterday',
    );
    const second = writes.run(
      'r1',
      'today',
      () => {
        sent.push('today');
        return Promise.resolve();
      },
      'r1 today',
    );
    expect([...writes.tapped()]).toEqual(['yesterday', 'today']);
    await Promise.resolve();
    expect(sent).toEqual(['yesterday']);
    release();
    const [a, b] = await Promise.all([first, second]);
    expect(sent).toEqual(['yesterday', 'today']);
    expect([a.latest, a.itemLatest]).toEqual([false, true]);
    expect([b.latest, b.itemLatest]).toEqual([true, true]);
    expect([...writes.tapped()]).toEqual([]);
  });

  it('reconciles an earlier server response without dropping pending day streak deltas', () => {
    const yesterday = addDays(TODAY, -1);
    const base: RoutineView = {
      ...routine,
      logs: [],
      targetDaysPerWeek: 2,
      currentWeeklyStreak: 0,
      bestWeeklyStreak: 0,
    };
    const optimistic = withDay(
      withDay(base, yesterday, { date: yesterday, value: 1, note: '' }, TODAY),
      TODAY,
      { date: TODAY, value: 1, note: '' },
      TODAY,
    );
    const answer1: RoutineView = {
      ...base,
      logs: [{ date: yesterday, value: 1, note: 'from server' }],
      todayLog: null,
      thisWeekDone: 1,
      currentWeeklyStreak: 0,
      bestWeeklyStreak: 0,
    };
    const next = reconciled(
      optimistic,
      answer1,
      yesterday,
      [{ date: TODAY, before: undefined, log: { date: TODAY, value: 1, note: '' } }],
      TODAY,
    );
    expect(next.thisWeekDone).toBe(2);
    expect(next.currentWeeklyStreak).toBe(1);
    expect(next.todayLog?.value).toBe(1);
    expect(next.logs.find((one) => one.date === yesterday)?.note).toBe('from server');
  });

  it('detects server today mismatch after midnight rollover and normalizes pasted notes', () => {
    const rolled: RoutineView = {
      ...routine,
      logs: [{ date: TODAY, value: 1, note: '' }],
      todayLog: null,
    };
    expect(todayMismatch(rolled, TODAY)).toBe(true);
    expect(todayMismatch({ ...rolled, todayLog: rolled.logs[0] }, TODAY)).toBe(false);
    expect(cleanNote('  line 1\r\n\tline 2\x00  ')).toBe('line 1\n line 2');
    expect(Array.from(cleanNote('🏃'.repeat(290)))).toHaveLength(280);
  });
});
