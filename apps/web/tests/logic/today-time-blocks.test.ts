/**
 * The plan of a day: blocks on a grid of a quarter of an hour inside 06:00 to
 * 23:00, where the next one goes, two changing places, what overlaps, what is
 * left of the day, what is read back from the browser, and what of today's
 * list a plan is made from.
 */
import { describe, expect, it } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import { minuteOfDay, planItems, type PlanSource } from '$lib/logic/today-plan-items.ts';
import {
  blockKey,
  changeBlock,
  dayPartOf,
  dayTotals,
  DAY_END_MIN,
  DAY_START_MIN,
  freeStart,
  keptPlan,
  MAX_BLOCKS,
  overlapsOf,
  placeBlock,
  readPlan,
  removeBlock,
  swapBlock,
  type TimeBlock,
} from '$lib/logic/today-time-blocks.ts';

const at = (hour: number, minute = 0): number => hour * 60 + minute;
const card = (refId: string, startMin: number, durationMin = 30): TimeBlock => ({
  kind: 'card',
  refId,
  startMin,
  durationMin,
});
const planOf = (...blocks: TimeBlock[]): readonly TimeBlock[] =>
  blocks.reduce<readonly TimeBlock[]>(placeBlock, []);
const starts = (blocks: readonly TimeBlock[]): string[] =>
  blocks.map((block) => `${block.refId}@${block.startMin}+${block.durationMin}`);

describe('placing a block', () => {
  it('puts it on the grid, inside the day, in the order of the day', () => {
    const plan = planOf(
      card('late', at(22, 50), 60),
      card('early', at(4)),
      card('odd', at(9, 8), 20),
    );
    expect(starts(plan)).toEqual([
      `early@${DAY_START_MIN}+30`,
      `odd@${at(9, 15)}+15`,
      `late@${DAY_END_MIN - 60}+60`,
    ]);
  });

  it('plans a thing once: placed again, it moves', () => {
    const plan = placeBlock(planOf(card('a', at(9)), card('b', at(10))), card('a', at(14)));
    expect(starts(plan)).toEqual([`b@${at(10)}+30`, `a@${at(14)}+30`]);
  });

  it('takes no more than a day holds, and still moves what is in it', () => {
    const full = planOf(...Array.from({ length: MAX_BLOCKS }, (_, i) => card(`c${i}`, at(9))));
    expect(placeBlock(full, card('one more', at(9)))).toBe(full);
    expect(changeBlock(full, 'card:c0', { startMin: at(20) })).toHaveLength(MAX_BLOCKS);
  });

  it('changes a length without running past the end of the day', () => {
    const plan = changeBlock(planOf(card('a', at(22))), 'card:a', { durationMin: 120 });
    expect(starts(plan)).toEqual([`a@${at(21)}+120`]);
  });

  it('takes one out, and leaves a plan without it as it is', () => {
    const plan = planOf(card('a', at(9)), card('b', at(10)));
    expect(starts(removeBlock(plan, 'card:a'))).toEqual([`b@${at(10)}+30`]);
    expect(changeBlock(plan, 'card:none', { startMin: at(12) })).toBe(plan);
  });
});

describe('the next free time', () => {
  const plan = planOf(card('a', at(9), 60), card('b', at(10, 30), 30), card('c', at(9, 15), 15));

  it.each([
    ['before the first', 30, at(8), at(8)],
    ['in a gap that is long enough', 30, at(9), at(10)],
    ['past a gap that is too short', 45, at(9), at(11)],
    ['from the next step of the grid', 15, at(11, 1), at(11, 15)],
    ['from the start of the day, asked in the night', 15, at(2), DAY_START_MIN],
  ])('%s', (_name, duration, from, expected) => {
    expect(freeStart(plan, duration, from)).toBe(expected);
  });

  it('is none once nothing that long is left of the day, or of the part asked for', () => {
    expect(freeStart(plan, 60, at(22, 15))).toBeUndefined();
    expect(freeStart(plan, 60, at(11, 15), at(12))).toBeUndefined();
    expect(freeStart(plan, 45, at(11, 15), at(12))).toBe(at(11, 15));
  });
});

describe('changing places', () => {
  it('keeps the time the two take up, so nothing after them moves', () => {
    const plan = planOf(card('a', at(9), 60), card('b', at(10, 30), 30), card('c', at(11)));
    const swapped = swapBlock(plan, 'card:a', 1);
    expect(starts(swapped)).toEqual([`b@${at(9)}+30`, `a@${at(10)}+60`, `c@${at(11)}+30`]);
    expect(swapBlock(swapped, 'card:a', -1).map((one) => one.refId)).toEqual(['a', 'b', 'c']);
  });

  it('does nothing past either end', () => {
    const plan = planOf(card('a', at(9)), card('b', at(10)));
    expect(swapBlock(plan, 'card:a', -1)).toBe(plan);
    expect(swapBlock(plan, 'card:b', 1)).toBe(plan);
    expect(swapBlock(plan, 'card:none', 1)).toBe(plan);
  });

  it('stays where the end of the day leaves no room for the other order', () => {
    const plan = planOf(card('a', at(22, 30)), card('b', at(22, 30)));
    expect(swapBlock(plan, 'card:a', 1)).toBe(plan);
    expect(swapBlock(plan, 'card:b', -1)).toBe(plan);
    // A longer one goes past a shorter: the order of the two is told by their lengths.
    const uneven = planOf(card('long', at(22), 60), card('short', at(22, 30)));
    expect(swapBlock(uneven, 'card:long', 1).map((one) => one.refId)).toEqual(['short', 'long']);
  });
});

describe('overlaps and totals', () => {
  it('names both of two that share time, and none that only touch', () => {
    const plan = planOf(card('a', at(9), 60), card('b', at(9, 45), 15), card('c', at(10)));
    const over = overlapsOf(plan);
    expect(over.get('card:a')?.map(blockKey)).toEqual(['card:b']);
    expect(over.get('card:b')?.map(blockKey)).toEqual(['card:a']);
    expect(over.has('card:c')).toBe(false);
  });

  it('counts what is ahead against what is left of the day', () => {
    const plan = planOf(
      card('done', at(9), 60),
      card('now', at(14), 60),
      card('later', at(20), 30),
    );
    expect(dayTotals(plan, at(14, 20))).toEqual({
      plannedMin: 150,
      aheadMin: 70,
      remainingMin: at(8, 40),
      overMin: 0,
    });
  });

  it('says how much is planned past the day where blocks pile up, and nothing left at night', () => {
    const plan = planOf(card('a', at(22), 60), card('b', at(22), 60));
    expect(dayTotals(plan, at(22)).overMin).toBe(60);
    expect(dayTotals(plan, at(23, 30))).toMatchObject({ aheadMin: 0, remainingMin: 0, overMin: 0 });
    expect(dayTotals([], at(3)).remainingMin).toBe(DAY_END_MIN - DAY_START_MIN);
  });

  it('puts a start in the part of the day it is in', () => {
    expect([at(6), at(11, 45), at(12), at(17, 45), at(18)].map(dayPartOf)).toEqual([
      'morning',
      'morning',
      'afternoon',
      'afternoon',
      'evening',
    ]);
  });
});

describe('a plan read back', () => {
  it('is the plan that was kept, with no title in it', () => {
    const plan = planOf(card('a', at(9)), { ...card('b', at(10)), kind: 'routine' });
    const named = plan.map((block) => ({ ...block, title: 'Secret name' }));
    expect(JSON.stringify(keptPlan(named))).not.toContain('Secret');
    expect(readPlan(JSON.parse(JSON.stringify(keptPlan(named))))).toEqual(plan);
  });

  it.each([undefined, null, 'text', 7, [], {}, { blocks: 'x' }, { blocks: [null, 3, {}] }])(
    'is empty for what is no plan: %j',
    (kept) => {
      expect(readPlan(kept)).toEqual([]);
    },
  );

  it('leaves out what is no block and keeps the rest inside the day', () => {
    const kept = {
      blocks: [
        { kind: 'diary', refId: 'd', startMin: 600, durationMin: 30 },
        { kind: 'card', refId: 'x'.repeat(500), startMin: 600, durationMin: 30 },
        { kind: 'card', refId: 'nan', startMin: 'soon', durationMin: 30 },
        { kind: 'card', refId: 'kept', startMin: 99_999, durationMin: 99_999 },
        ...Array.from({ length: 200 }, (_, i) => card(`c${i}`, at(9))),
      ],
    };
    const plan = readPlan(kept);
    expect(plan.length).toBeLessThanOrEqual(MAX_BLOCKS);
    expect(plan.some((block) => block.refId === 'kept')).toBe(true);
    expect(plan.every((block) => block.startMin + block.durationMin <= DAY_END_MIN)).toBe(true);
    expect(plan.map((block) => block.refId)).not.toContain('d');
  });
});

describe('what a day is planned from', () => {
  const SEOUL = 'Asia/Seoul';
  const here = { workspace: { workspaceId: 'here' } };
  const own = { workspace: { workspaceId: 'own-space' } };
  const NINE_IN_SEOUL = Date.UTC(2026, 11, 27, 0, 0);
  const source: PlanSource = {
    cards: [
      { ...here, cardId: 'c1', boardId: 'b', boardTitle: 'Board', title: 'Late', overdueDays: 2 },
      { ...own, cardId: 'c2', boardId: 'p', boardTitle: 'Mine', title: 'Private', overdueDays: 0 },
    ],
    units: [{ ...here, unitId: 'u1', courseId: 'k', courseTitle: 'Course', title: 'Unit' }],
    reviews: [
      {
        ...here,
        id: 'r1',
        unitId: 'u2',
        containerId: 'k',
        courseTitle: 'Course',
        unitTitle: 'Again',
        overdueDays: 0,
      },
    ],
    meetings: [
      {
        ...here,
        meetingId: 'm1',
        containerId: 'k',
        courseTitle: 'Course',
        title: 'Seminar',
        startsAt: NINE_IN_SEOUL,
        endsAt: NINE_IN_SEOUL + 90 * 60_000,
      },
      {
        ...here,
        meetingId: 'm2',
        containerId: 'k',
        courseTitle: 'Course',
        title: 'Tomorrow',
        startsAt: NINE_IN_SEOUL + 86_400_000,
      },
    ],
  };
  const items = planItems(source, [{ id: 'h1', title: 'Stretch', done: true }], {
    workspaceId: 'here',
    today: '2026-12-27' as CalendarDate,
    timeZone: SEOUL,
  });

  it('is of the open workspace alone, and of the meetings of today on the reader’s clock', () => {
    expect(items.map((item) => item.title)).toEqual([
      'Seminar',
      'Late',
      'Unit',
      'Again',
      'Stretch',
    ]);
    expect(items[0]).toMatchObject({ startMin: at(9), durationMin: 90 });
    expect(minuteOfDay(NINE_IN_SEOUL, 'UTC')).toBe(0);
  });

  it('aims a focus at the card, the unit under review, and the routine', () => {
    expect(items.map((item) => item.target.kind)).toEqual([
      'meeting',
      'card',
      'unit',
      'unit',
      'routine',
    ]);
    expect(items[3]?.target).toEqual({
      kind: 'unit',
      workspaceId: 'here',
      containerId: 'k',
      refId: 'u2',
    });
    expect(items[1]?.overdue).toBe(true);
    expect(items[4]?.done).toBe(true);
  });
});
