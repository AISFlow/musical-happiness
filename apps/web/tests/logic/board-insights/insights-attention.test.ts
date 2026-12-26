/**
 * What of a board asks for attention (`insights-attention.ts`), at a held
 * moment and in a reader's zone: which open cards are overdue, due within
 * three days or nobody's, who holds how many open and done cards, and how
 * much was completed lately, by the board's own date where it keeps one.
 */
import { describe, expect, it } from 'vitest';

import {
  assigneeLoadOf,
  attentionOf,
  throughputOf,
  type AttentionBy,
} from '$lib/features/board-insights/insights-attention.ts';
import { completionOf, type InsightsCard } from '$lib/features/board-insights/insights-math.ts';
import { completionDateOf, namesCompletion } from '$lib/logic/board-insights-completion.ts';
import type { PropertyTemplate, PropertyValue } from '$lib/logic/wire.ts';

import { BOARD, card, DUE, HELPERS, NAMES, OWNER, STATUS } from './fixtures.ts';

/** Noon on Wednesday 16 December 2026 in Seoul. */
const NOW = Date.UTC(2026, 11, 16, 3);
const CLOCK = { nowMs: NOW, timeZone: 'Asia/Seoul', weekStart: 1 as const };
const done = completionOf(BOARD);
const BY: AttentionBy = { due: DUE, person: OWNER, done };

const dueOn = (id: string, day: PropertyValue | undefined, more = {}): InsightsCard =>
  card(id, { status: 'doing', owner: 'ada', ...(day ? { due: day } : {}), ...more });

/** The identifiers of the cards of each group. */
function groupsOf(cards: InsightsCard[], by: AttentionBy = BY, clock = CLOCK) {
  const attention = attentionOf(cards, by, NAMES, clock);
  return Object.fromEntries(
    (attention?.groups ?? []).map((group) => [group.id, group.cards.map((one) => one.id)]),
  );
}

describe('the open cards that ask for attention', () => {
  it('are overdue before today, and due soon from today to three days after it', () => {
    const cards = [
      dueOn('in4', { from: '2026-12-20' }),
      dueOn('in3', { from: '2026-12-19' }),
      dueOn('today', { from: '2026-12-16' }),
      dueOn('yesterday', { from: '2026-12-15' }),
      dueOn('lastYear', { from: '2025-12-31' }),
      dueOn('none', undefined),
    ];
    expect(groupsOf(cards)).toEqual({
      overdue: ['lastYear', 'yesterday'],
      dueSoon: ['today', 'in3'],
      unassigned: [],
    });
    const soon = attentionOf(cards, BY, NAMES, CLOCK)?.groups[1]?.cards;
    expect(soon?.map((one) => [one.due, one.daysLeft])).toEqual([
      ['2026-12-16', 0],
      ['2026-12-19', 3],
    ]);
  });

  it('are read by the last day of a range, and by the reader’s day of a moment', () => {
    const cards = [
      dueOn('range', { from: '2026-12-01', to: '2026-12-17' }),
      // 00:30 on the 16th in Seoul, still the 15th in UTC.
      dueOn('moment', { from: Date.UTC(2026, 11, 15, 15, 30) }),
    ];
    expect(groupsOf(cards)).toMatchObject({ overdue: [], dueSoon: ['moment', 'range'] });
    const utc = { ...CLOCK, timeZone: 'UTC' };
    expect(groupsOf(cards, BY, utc)).toMatchObject({ overdue: ['moment'], dueSoon: ['range'] });
  });

  it('are never those done, and count once where they are in two groups', () => {
    const cards = [
      dueOn('late', { from: '2026-12-10' }, { owner: '' }),
      dueOn('finished', { from: '2026-12-10' }, { status: 'done', owner: '' }),
      dueOn('nobody', undefined, { owner: '' }),
      dueOn('fine', { from: '2027-01-30' }),
    ];
    const attention = attentionOf(cards, BY, NAMES, CLOCK);
    expect(groupsOf(cards)).toEqual({
      overdue: ['late'],
      dueSoon: [],
      // Those with a day come first.
      unassigned: ['late', 'nobody'],
    });
    expect(attention).toMatchObject({ open: 3, flagged: 2, doneOverdue: 1 });
  });

  it('name their people, and leave out what the board has no property for', () => {
    const cards = [dueOn('a', { from: '2026-12-01' }, { helpers: ['grace', 'linus'] })];
    const byHelpers = attentionOf(cards, { ...BY, person: HELPERS }, NAMES, CLOCK);
    expect(byHelpers?.groups[0]?.cards[0]?.people).toEqual(['Grace', 'Linus']);
    expect(Object.keys(groupsOf(cards, { ...BY, person: undefined }))).toEqual([
      'overdue',
      'dueSoon',
    ]);
    expect(Object.keys(groupsOf(cards, { ...BY, due: undefined }))).toEqual(['unassigned']);
    expect(
      attentionOf(cards, { due: undefined, person: undefined, done }, NAMES, CLOCK),
    ).toBeUndefined();
  });

  it('are all of the cards where the board cannot say what is done', () => {
    const cards = [dueOn('a', { from: '2026-12-01' }, { status: 'done' })];
    expect(groupsOf(cards, { ...BY, done: undefined })).toMatchObject({ overdue: ['a'] });
  });
});

describe('the open and done cards of each person', () => {
  it('put the most open first and nobody last, and part each person’s cards in two', () => {
    if (!done) throw new Error('the board says what is done');
    const cards = [
      card('1', { owner: 'ada', status: 'done' }),
      card('2', { owner: 'ada', status: 'done' }),
      card('3', { owner: 'ada', status: 'doing' }),
      card('4', { owner: 'grace', status: 'doing' }),
      card('5', { owner: 'grace', status: 'blocked' }),
      card('6', { status: 'planned' }),
      card('7', { status: 'planned' }),
      card('8', { status: 'planned' }),
    ];
    const load = assigneeLoadOf(cards, OWNER, done, NAMES);
    expect(load.rows.map((row) => [row.label, row.open, row.done])).toEqual([
      ['Grace', ['4', '5'], []],
      ['Ada', ['3'], ['1', '2']],
      ['Unassigned', ['6', '7', '8'], []],
    ]);
  });
});

describe('the throughput', () => {
  const COMPLETED: PropertyTemplate = {
    id: 'completed',
    name: 'Completed on',
    type: 'date',
    options: [],
  };
  const finished = (id: string, updatedAt: number, completed?: string): InsightsCard => ({
    ...card(id, { status: 'done', ...(completed ? { completed: { from: completed } } : {}) }),
    updatedAt,
  });
  const DAY = 24 * 60 * 60 * 1000;
  const counts = (cards: InsightsCard[], by?: PropertyTemplate) => {
    if (!done) throw new Error('the board says what is done');
    const { recent, ...whole } = throughputOf(cards, done, by, CLOCK);
    const spans = recent.spans.map((span) => span.count);
    return { ...whole, by: recent.by?.id, undated: recent.undated, spans };
  };

  it('counts completions by the board’s own date, today and the days before it', () => {
    const cards = [
      finished('today', 0, '2026-12-16'),
      finished('6 ago', 0, '2026-12-10'),
      finished('7 ago', 0, '2026-12-09'),
      finished('29 ago', 0, '2026-11-17'),
      finished('30 ago', 0, '2026-11-16'),
      finished('planned', 0, '2026-12-17'),
      finished('undated', NOW),
      { ...card('open', { status: 'doing', completed: { from: '2026-12-16' } }), updatedAt: NOW },
    ];
    expect(counts(cards, COMPLETED)).toEqual({
      total: 8,
      done: 7,
      by: 'completed',
      undated: 1,
      spans: [2, 4],
    });
  });

  it('reads the same days whichever cards are counted, and says how many have none', () => {
    const undated = [finished('a', NOW), finished('b', NOW - 2 * DAY)];
    const whole = [...undated, finished('c', NOW, '2026-12-15')];
    // The board has the date: a view of cards without one never falls back to their last change.
    expect(counts(undated, COMPLETED)).toMatchObject({
      by: 'completed',
      undated: 2,
      spans: [0, 0],
    });
    expect(counts(whole, COMPLETED)).toMatchObject({ by: 'completed', undated: 2, spans: [1, 1] });
  });

  it('counts done cards by their last change on a board without the date', () => {
    const cards = [
      finished('now', NOW),
      // The server's clock may run a little ahead of the reader's.
      finished('ahead', NOW + DAY),
      finished('10 days', NOW - 10 * DAY),
      finished('long ago', NOW - 90 * DAY),
      { ...card('open', { status: 'doing' }), updatedAt: NOW },
    ];
    expect(counts(cards)).toEqual({
      total: 5,
      done: 4,
      by: undefined,
      undated: 0,
      spans: [2, 3],
    });
  });

  it('counts a comment as a change, as the card’s last change is shown', () => {
    const commented = (id: string, lastCommentAt: number): InsightsCard => ({
      ...finished(id, NOW - 90 * DAY),
      lastCommentAt,
    });
    const cards = [
      commented('today', NOW),
      commented('ahead', NOW + DAY),
      commented('10 days', NOW - 10 * DAY),
      commented('older than the change', NOW - 200 * DAY),
      commented('never', 0),
      // The later of the two is the last change.
      { ...finished('changed since', NOW), lastCommentAt: NOW - 90 * DAY },
    ];
    expect(counts(cards)).toMatchObject({ done: 6, by: undefined, undated: 0, spans: [3, 4] });
    // Where the board has the date, a comment completes nothing.
    expect(counts(cards, COMPLETED)).toMatchObject({ undated: 6, spans: [0, 0] });
  });

  it('is nothing of nothing on a board with no cards', () => {
    expect(counts([])).toEqual({ total: 0, done: 0, by: undefined, undated: 0, spans: [0, 0] });
  });
});

describe('the date of completion a board keeps', () => {
  const date = (id: string, name: string): PropertyTemplate => ({
    id,
    name,
    type: 'date',
    options: [],
  });

  it('is a date named for it, never a plan and never the due date', () => {
    for (const name of [
      'Completed',
      'Completed on',
      'Done',
      'Date closed',
      'Done date',
      'Finished at',
      '완료일',
    ]) {
      expect(namesCompletion(name), name).toBe(true);
    }
    for (const name of [
      'Due',
      'Start',
      'Target completion',
      'Not done',
      'Completion deadline',
      'Completion estimate',
      'Estimated completion',
      'Scheduled completion',
      'Projected completion',
      'Anticipated completion',
      'Completion ETA',
      '완료 예정일',
      '완료 예상일',
      '예상 완료일',
      '완료 희망일',
      '완료 추정일',
      '미완료',
      '마감일',
      // A planned end, the pair of a start: never the day a card was done.
      'Start date',
      'End date',
      '시작일',
      '종료일',
      '종료 날짜',
      '계약 종료일',
      '시작 ~ 완료',
    ]) {
      expect(namesCompletion(name), name).toBe(false);
    }
    const properties = [
      STATUS,
      date('due', 'Done by'),
      date('plan', '완료 목표일'),
      date('on', '완료일'),
    ];
    expect(completionDateOf(properties, 'due')?.id).toBe('on');
    expect(completionDateOf(properties, 'on')).toBeUndefined();
    expect(completionDateOf([{ ...date('x', 'Done'), type: 'checkbox' }], null)).toBeUndefined();
  });

  it('is never the date the board falls back to for its due date', () => {
    const [on, start] = [date('on', 'Completed on'), date('start', 'Start')];
    for (const named of [undefined, null, 'deleted', 'status']) {
      expect(completionDateOf([STATUS, on], named), String(named)).toBeUndefined();
      expect(completionDateOf([on, start], named), String(named)).toBeUndefined();
      expect(completionDateOf([start, on], named)?.id, String(named)).toBe('on');
    }
    expect(completionDateOf([on, start], 'start')?.id).toBe('on');
  });
});
