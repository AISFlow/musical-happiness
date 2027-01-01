/**
 * Cards dropped on a board while an earlier drop waits for the store to answer
 * (kanban/card-drops.svelte.ts): its columns keep what every drop did until the last is answered.
 */
import { describe, expect, it, vi } from 'vitest';

import { CardDrops } from '$lib/features/views/kanban/card-drops.svelte.ts';
import { cardLists } from '$lib/features/views/kanban/kanban.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

const cardById = new Map(['a', 'b', 'c', 'd'].map((id) => [id, { id } as Card]));
const column = (id: string, cardIds: string): BoardGroup => ({
  option: { id, label: id, color: 'default' },
  cards: Array.from(cardIds).flatMap((cardId) => cardById.get(cardId) ?? []),
});

/** A board of two columns whose store is answered for by hand: the drops, in their turn. */
function openBoard() {
  const answers: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const dropCards = vi.fn(
    () => new Promise<void>((resolve, reject) => answers.push({ resolve, reject })),
  );
  let groups = [column('todo', 'ab'), column('done', 'c')];
  const drops: CardDrops = new CardDrops(() => ({
    board: { dropCards } as unknown as BoardStore,
    view: { id: 'v1' } as BoardView,
    selection: { has: () => false, clear: vi.fn() } as never,
    order: ['a', 'b', 'c', 'd'],
    lists: cardLists(drops.shown(groups, cardById)),
  }));
  /** The cards of the columns the store has now. */
  const has = (todo: string, done: string) => {
    groups = [column('todo', todo), column('done', done)];
  };
  const shown = () =>
    drops.shown(groups, cardById).map(({ cards }) => cards.map(({ id }) => id).join(''));
  /** `a` below `c`, and then `b` above it. */
  const dropBoth = () => {
    const under = [drops.drop(['a'], 'done', 1, true), drops.drop(['b'], 'done', 0, true)];
    expect(shown()).toEqual(['', 'bca']);
    return under;
  };
  return { answers, dropBoth, dropCards, drops, groups: () => groups, has, shown };
}

describe('cards dropped while an earlier drop waits', () => {
  it.each([
    ['in their turn', [0, 'b', 'ca'], 1],
    ['the later one first', [1, 'a', 'bc'], 0],
  ] as const)(
    'stay where they were dropped, answered %s',
    async (_order, [first, todo, done], last) => {
      const { answers, dropBoth, dropCards, drops, groups, has, shown } = openBoard();
      const under = dropBoth();
      // The later drop is told among the cards the earlier one left there.
      expect(dropCards).toHaveBeenLastCalledWith({
        viewId: 'v1',
        cardIds: ['b'],
        optionId: 'done',
        index: 0,
        shown: ['c', 'a'],
      });
      has(todo, done);
      answers[first]?.resolve();
      await under[first];
      expect([drops.settling, ...shown()]).toEqual([true, '', 'bca']);
      has('', 'bca');
      answers[last]?.resolve();
      await under[last];
      expect(drops.settling).toBe(false);
      expect(drops.shown(groups(), cardById)).toBe(groups());
    },
  );

  it.each([
    ['earlier', 0, ['a', 'bc'], 1],
    ['later', 1, ['b', 'ca'], 0],
  ] as const)('go back at once when the %s is refused, and it alone', async (_, no, now, other) => {
    const { answers, dropBoth, drops, shown } = openBoard();
    const under = dropBoth();
    answers[no]?.reject(new Error('refused'));
    await expect(under[no]).rejects.toThrow('refused');
    expect([drops.settling, ...shown()]).toEqual([true, ...now]);
    answers[other]?.reject(new Error('refused too'));
    await expect(under[other]).rejects.toThrow('refused too');
    expect([drops.settling, ...shown()]).toEqual([false, 'ab', 'c']);
  });

  it('keep their place among the cards that come and go meanwhile', async () => {
    const { answers, drops, groups, has, shown } = openBoard();
    has('a', 'bc');
    const under = drops.drop(['a'], 'done', Number.POSITIVE_INFINITY, true);
    expect(shown()).toEqual(['', 'bca']);
    has('a', 'bcd');
    expect(shown()).toEqual(['', 'bcad']);
    // Below the nearest of those it was dropped below, once the last of them is gone.
    has('a', 'bd');
    expect(shown()).toEqual(['', 'bad']);
    has('a', 'd');
    expect(shown()).toEqual(['', 'ad']);
    const later = column('later', 'b');
    const [, , untouched] = drops.shown([...groups(), later], cardById);
    expect(untouched).toBe(later);
    // Deleted meanwhile: in no column.
    has('', 'd');
    expect(shown()).toEqual(['', 'd']);
    answers[0]?.resolve();
    await under;
  });
});
