/**
 * Drops that keep coming, none of the two seconds without one in which all of them are forgotten:
 * an old one goes alone, once no undo that is still to come is found by what it was answered with.
 */
import { beforeEach, expect, it, onTestFinished, vi } from 'vitest';

import type { CardMovesOutput } from '$lib/state/backend.ts';

import { held } from '../support/held.ts';
import { openFirstBoard, STATUS } from './support.ts';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
  onTestFinished(() => void vi.useRealTimers());
});

/** A board whose moves are done and answered as they are let (`0.`, then `0`), or both at once. */
async function opened() {
  const made = await openFirstBoard();
  const { backend, board, workspace } = made;
  const move = backend.moveViewCards.bind(backend);
  const turns: { serve: () => Promise<CardMovesOutput>; tell: () => Promise<void> }[] = [];
  backend.moveViewCards = (...asked) => {
    const { promise, answer } = held<CardMovesOutput>();
    let done: Promise<CardMovesOutput> | undefined;
    const serve = () => (done ??= move(...asked));
    turns.push({
      serve,
      tell: async () => {
        answer(await serve());
      },
    });
    return promise;
  };
  const columns = () => board.cards.map(({ title, fields }) => [title, fields.properties[STATUS]]);
  const drop = (title: string, optionId: string) => {
    const cardIds = board.cards.filter((card) => card.title === title).map(({ id }) => id);
    return board.dropCards({ viewId: board.views[0]?.id ?? '', cardIds, optionId });
  };
  const undoAll = async () => {
    while (workspace.undo.canUndo) {
      vi.advanceTimersByTime(1);
      await workspace.undoLast();
    }
  };
  return { columns, drop, turns, undoAll };
}

it('goes over the answers of the last seconds alone, and undoes them all', async () => {
  const { columns, drop, turns, undoAll } = await opened();
  const start = columns();
  /** How often the versions of each answer were read since. */
  const reads: number[] = [];
  for (let no = 0; no < 20; no += 1) {
    vi.advanceTimersByTime(1000);
    reads.fill(0);
    const dropped = drop('Alpha', no % 2 === 0 ? 'doing' : 'done');
    const turn = turns[no];
    if (!turn) throw new Error('nothing was asked of the server');
    const { cards } = await turn.serve();
    reads.push(0);
    for (const card of cards) {
      const { updatedAt } = card;
      const read = () => ((reads[no] = (reads[no] ?? 0) + 1), updatedAt);
      Object.defineProperty(card, 'updatedAt', { get: read, enumerable: true });
    }
    await turn.tell();
    await dropped;
  }
  expect(reads.at(-2)).toBeGreaterThan(0);
  expect(reads.slice(0, -4)).toEqual(Array.from({ length: 16 }, () => 0));
  await undoAll();
  expect(columns()).toEqual(start);
});

// `+3` is three seconds without a word.
it.each([
  ['tells an earlier one answered late', 'Alpha doing, Alpha done, 1., 0., 1, +3, 0, Beta done, 2'],
  ['is told by a later one done first', 'Alpha doing, Alpha done, 1., 0., 0, +3, Beta done, 2, 1'],
])('stays as long as it %s', async (_, steps) => {
  const { columns, drop, turns, undoAll } = await opened();
  const start = columns();
  const drops: Promise<boolean>[] = [];
  for (const step of steps.split(', ')) {
    vi.advanceTimersByTime(1);
    const [what = '', optionId] = step.split(' ');
    const no = Number.parseInt(what, 10);
    if (optionId) drops.push(drop(what, optionId));
    else if (what.startsWith('+')) vi.advanceTimersByTime(no * 1000);
    else if (what.endsWith('.')) await turns[no]?.serve();
    else {
      await turns[no]?.tell();
      expect(await drops[no]).toBe(true);
    }
  }
  await undoAll();
  expect(columns()).toEqual(start);
});
