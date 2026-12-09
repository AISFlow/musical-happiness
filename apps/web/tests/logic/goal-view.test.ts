import { describe, expect, it } from 'vitest';

import {
  alignmentOrder,
  formatValue,
  historyEnds,
  keyResultFigure,
  searchWords,
  sliderStep,
  sparkline,
  statusCounts,
  toneOf,
  wholePercent,
} from '$lib/logic/goal-view.ts';
import type { GoalView, KeyResultView } from '$lib/logic/goal-wire.ts';

function view(
  id: string,
  parentGoalId: string | null,
  status: GoalView['goal']['status'],
): GoalView {
  return {
    goal: {
      id,
      workspaceId: 'w',
      parentGoalId,
      ownerUserId: 'u',
      createdBy: 'u',
      title: id,
      description: '',
      periodLabel: '2026 Q4',
      startDate: null,
      dueDate: null,
      status,
      sortOrder: 0,
      archivedAt: null,
      createdAt: 0,
      updatedAt: 0,
    },
    progressPercent: 0,
    keyResults: [],
    latestCheckin: null,
    needsCheckin: true,
  };
}

describe('the goals screen without the DOM', () => {
  it('puts each goal of the top level before the goals aligned under it', () => {
    const goals = [
      view('q1', 'year', 'on_track'),
      view('year', null, 'on_track'),
      view('orphan', 'gone', 'at_risk'),
      view('q2', 'year', 'off_track'),
    ];
    expect(alignmentOrder(goals).map(({ view: v, depth }) => [v.goal.id, depth])).toEqual([
      ['year', 0],
      ['q1', 1],
      ['q2', 1],
      ['orphan', 0],
    ]);
  });

  it('counts the goals of each light, and a dropped goal in none', () => {
    const goals = [
      view('a', null, 'on_track'),
      view('b', null, 'on_track'),
      view('c', null, 'achieved'),
      view('d', null, 'dropped'),
    ];
    expect(statusCounts(goals)).toEqual({ on_track: 2, at_risk: 0, off_track: 0, achieved: 1 });
    expect(
      ['on_track', 'at_risk', 'off_track', 'achieved', 'dropped'].map((s) => toneOf(s as never)),
    ).toEqual(['green', 'yellow', 'red', 'blue', 'gray']);
  });

  it('draws the sparkline from the bottom (0%) to the top (100%), one point in the middle', () => {
    const line = sparkline(
      [
        { postedAt: 1, progressPercent: 0, status: 'off_track' },
        { postedAt: 2, progressPercent: 50, status: 'at_risk' },
        { postedAt: 3, progressPercent: 100, status: 'achieved' },
      ],
      120,
      60,
      10,
    );
    expect(line.path).toBe('M10 50 L60 30 L110 10');
    expect(line.points.map((p) => p.status)).toEqual(['off_track', 'at_risk', 'achieved']);
    const one = sparkline([{ postedAt: 1, progressPercent: 25, status: 'on_track' }], 120, 60, 10);
    expect(one.points).toEqual([{ x: 60, y: 40, status: 'on_track' }]);
    expect(sparkline([], 120, 60, 10)).toEqual({ path: '', points: [] });
    expect(historyEnds([])).toBeUndefined();
  });

  it('writes a key result as current / target with its unit and clamps a percentage', () => {
    const kr = { currentValue: 2.5, targetValue: 10, unit: 'h' } as KeyResultView;
    expect(keyResultFigure(kr, 'en')).toBe('2.5 / 10 h');
    expect(formatValue(1234.567, 'en')).toBe('1,234.57');
    expect([wholePercent(-3), wholePercent(49.6), wholePercent(140), wholePercent(NaN)]).toEqual([
      0, 50, 100, 0,
    ]);
    expect([sliderStep(0, 1), sliderStep(0, 10), sliderStep(100, 0), sliderStep(5, 5)]).toEqual([
      0.01, 0.1, 1, 1,
    ]);
  });

  it('steps a slider so that it reaches the far end of a key result', () => {
    expect([sliderStep(0, 10.5), sliderStep(0.5, 20), sliderStep(0, 0.125)]).toEqual([
      0.1, 0.1, 0.001,
    ]);
    for (const [start, target] of [
      [0, 10.5],
      [0.5, 20],
      [20, 0.5],
      [3, 1003],
    ] as const) {
      const steps = Math.abs(target - start) / sliderStep(start, target);
      expect(Math.abs(steps - Math.round(steps)), `${start} to ${target}`).toBeLessThan(1e-6);
    }
  });

  it('asks the list for the first eight words of a search, as the server takes no more', () => {
    expect(searchWords('  one two  three ')).toBe('one two three');
    expect(searchWords('a b c d e f g h i j')).toBe('a b c d e f g h');
    expect(searchWords('   ')).toBe('');
  });
});
