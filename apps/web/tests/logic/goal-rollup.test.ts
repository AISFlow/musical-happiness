/** The boards a goal counts cards of, added up, and the check-in drafted from them. */
import { describe, expect, it } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import type { GoalPace } from '$lib/logic/goal-forecast.ts';
import {
  boardResults,
  draftOf,
  linkedBoard,
  rollupOf,
  withDraft,
  type DraftWords,
  type LinkedBoard,
} from '$lib/logic/goal-rollup.ts';
import type { GoalView, KeyResultView } from '$lib/logic/goal-wire.ts';
import { workBoard } from '$lib/logic/my-work.ts';
import type { Card, Container } from '$lib/logic/wire.ts';

const kr = (change: Partial<KeyResultView>): KeyResultView =>
  ({
    title: 'Cards',
    sourceKind: 'board_cards_done',
    sourceContainerId: 'b1',
    sourceReadable: true,
    ...change,
  }) as KeyResultView;

const BOARD = {
  id: 'b1',
  title: 'Secret launch',
  kind: 'board',
  visibility: 'open',
  doneWhen: { kind: 'checkbox', propertyId: 'ok' },
  dueDatePropertyId: 'due',
  cardProperties: [
    { id: 'ok', name: 'Done', type: 'checkbox', options: [] },
    { id: 'due', name: 'Due', type: 'date', options: [] },
  ],
} as unknown as Container;

const card = (due: string, done = false, isTemplate = false): Card =>
  ({
    id: `${due} ${done}`,
    title: 'One',
    fields: { isTemplate, properties: { due: { from: due }, ...(done && { ok: 'true' }) } },
  }) as unknown as Card;

const reader = { today: '2026-12-11' as CalendarDate, timeZone: 'Asia/Seoul' };
const CARDS = [
  card('2026-12-10'),
  card('2026-12-11'),
  card('2026-12-01', true),
  card('2026-12-01', false, true),
];

describe('the boards a goal is linked to', () => {
  it('are those here that the reader reads, by the key results that count their cards', () => {
    const here = [
      { id: 'b1', kind: 'board' },
      { id: 'w1', kind: 'wiki' },
    ] as const;
    const results = [
      kr({ id: 'counts' }),
      kr({ id: 'share', sourceKind: 'board_cards_percent' }),
      kr({ id: 'hours', sourceKind: 'time_hours' }),
      kr({ id: 'hidden', sourceReadable: false }),
      kr({ id: 'gone', sourceContainerId: null }),
      kr({ id: 'elsewhere', sourceContainerId: 'b2' }),
      kr({ id: 'no board', sourceContainerId: 'w1' }),
    ];
    expect(boardResults(results, here).map(({ id }) => id)).toEqual(['counts', 'share']);
  });

  it('count their cards done and late, and no template', () => {
    const board = linkedBoard(workBoard(BOARD, true), CARDS, reader);
    expect(board).toMatchObject({ total: 3, done: 1, overdue: 1, ruled: true });
    const unruled = linkedBoard(workBoard({ ...BOARD, doneWhen: null }, true), CARDS, reader);
    expect(unruled).toMatchObject({ total: 3, done: 0, overdue: 2, ruled: false });
    expect(rollupOf([board, unruled])).toEqual({ total: 6, done: 1, overdue: 3, percent: 17 });
    expect(rollupOf([]).percent).toBeUndefined();
  });
});

describe('the draft of a check-in', () => {
  const words: DraftWords = {
    progress: (percent, gained) => `at ${percent}${gained === undefined ? '' : `, ${gained} more`}`,
    pace: ({ state }) => state,
    keyResult: ({ title }) => title,
    linked: ({ done, total }) => `${done} of ${total}`,
  };
  const view = (keyResults: KeyResultView[]): GoalView =>
    ({ progressPercent: 45, keyResults, latestCheckin: { progressPercent: 33 } }) as GoalView;
  const board = linkedBoard(workBoard(BOARD, true), CARDS, reader);
  const pace: GoalPace = { state: 'behind', progress: 45, elapsed: 90, deadline: undefined };
  const undated: GoalPace = { ...pace, state: 'no_window', elapsed: undefined };

  it('says the progress and what it gained, the pace, the key results and how many cards', () => {
    const draft = draftOf(view([kr({})]), { pace, boards: [board] }, words);
    expect(draft).toBe('- at 45, 12 more\n- behind\n- Cards\n- 1 of 3');
    // Everyone who reads the goal reads the check-in, whether they read the board or not.
    expect(draft).not.toContain(BOARD.title);
  });

  it('counts no card of a board that is not open to everyone who reads the check-in', () => {
    const closed = { ...BOARD, visibility: 'private' } as Container;
    const hidden = linkedBoard(workBoard(closed, true), [...CARDS, ...CARDS], reader);
    const linkedLine = (...boards: LinkedBoard[]) =>
      draftOf(view([]), { pace: undated, boards }, words).split('\n')[1];
    expect(hidden).toMatchObject({ total: 6, open: false });
    expect(linkedLine(hidden)).toBeUndefined();
    expect(linkedLine(hidden, board)).toBe('- 1 of 3');
  });

  it('says no gain where the last check-in made the progress, and nothing it does not know', () => {
    const none = { pace: undated, boards: [] };
    expect(draftOf(view([]), none, words)).toBe('- at 45');
    const still = { ...view([kr({})]), progressPercent: 33 };
    expect(draftOf(still, none, words)).toBe('- at 33\n- Cards');
    const many = Array.from({ length: 9 }, () => kr({}));
    expect(draftOf(view(many), none, words).split('\n')).toHaveLength(6);
  });

  it.each([
    ['fills what is empty', '', '', '- new'],
    ['goes after what is written', 'Mine\n\n', '', 'Mine\n- new'],
    ['takes the place of the one before it', 'Mine\n- old\nMore', '- old', 'Mine\n- new\nMore'],
    ['leaves one that was written on', '- old, and more', '- old', '- old, and more\n- new'],
    ['leaves one that was written before', 'So - old\nMore', '- old', 'So - old\nMore\n- new'],
    ['finds the one on lines of its own', '- old one\n- old', '- old', '- old one\n- new'],
  ])('%s', (_name, note, before, whole) => {
    expect(withDraft(note, '- new', { before, max: 99 })).toBe(whole);
  });

  it('goes in whole or not at all, by whole characters', () => {
    expect(withDraft('🚢🚢', '- new', { before: '', max: 8 })).toBe('🚢🚢\n- new');
    expect(withDraft('🚢🚢', '- new', { before: '', max: 7 })).toBeUndefined();
  });
});
