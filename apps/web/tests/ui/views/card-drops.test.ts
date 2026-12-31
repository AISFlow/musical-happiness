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

const cardById = new Map(['a', 'b', 'c'].map((id) => [id, { id } as Card]));
const column = (id: string, ...cardIds: string[]): BoardGroup => ({
  option: { id, label: id, color: 'default' },
  cards: cardIds.flatMap((cardId) => cardById.get(cardId) ?? []),
});

/** A board of two columns, whose store is answered for by hand: the drops, in their turn. */
function openBoard() {
  const groups = [column('todo', 'a', 'b'), column('done', 'c')];
  const answers: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const dropCards = vi.fn(
    () => new Promise<void>((resolve, reject) => answers.push({ resolve, reject })),
  );
  const drops: CardDrops = new CardDrops(() => ({
    board: { dropCards } as unknown as BoardStore,
    view: { id: 'v1' } as BoardView,
    selection: { has: () => false, clear: vi.fn() } as never,
    order: ['a', 'b', 'c'],
    lists: cardLists(drops.shown(groups, cardById)),
  }));
  const shown = () =>
    drops.shown(groups, cardById).map(({ cards }) => cards.map(({ id }) => id).join(''));
  return { answers, dropCards, drops, groups, shown };
}

describe('cards dropped while an earlier drop waits', () => {
  it.each([
    ['in their turn', 0, 1],
    ['the later one first', 1, 0],
  ])('stay where they were dropped until both are answered: %s', async (_order, first, last) => {
    const { answers, dropCards, drops, groups, shown } = openBoard();
    const under = [drops.drop(['a'], 'done', 1, true), drops.drop(['b'], 'done', 0, true)];
    expect(shown()).toEqual(['', 'bca']);
    // The later drop is told among the cards the earlier one left there.
    expect(dropCards).toHaveBeenLastCalledWith({
      viewId: 'v1',
      cardIds: ['b'],
      optionId: 'done',
      index: 0,
      shown: ['c', 'a'],
    });
    answers[first]?.resolve();
    await under[first];
    expect([drops.settling, ...shown()]).toEqual([true, '', 'bca']);
    answers[last]?.resolve();
    await under[last];
    expect(drops.settling).toBe(false);
    expect(drops.shown(groups, cardById)).toBe(groups);
  });

  it('go back where they came from when a drop is refused, once none waits', async () => {
    const { answers, drops, shown } = openBoard();
    const refused = drops.drop(['a'], 'done', 1, true);
    const waiting = drops.drop(['b'], 'done', 0, true);
    answers[0]?.reject(new Error('refused'));
    await expect(refused).rejects.toThrow('refused');
    expect([drops.settling, ...shown()]).toEqual([true, '', 'bca']);
    answers[1]?.reject(new Error('refused too'));
    await expect(waiting).rejects.toThrow('refused too');
    expect([drops.settling, ...shown()]).toEqual([false, 'ab', 'c']);
    // The next drop is counted anew.
    const next = drops.drop(['c'], 'todo', 0, true);
    expect(shown()).toEqual(['cab', '']);
    answers[2]?.resolve();
    await next;
    expect(drops.settling).toBe(false);
  });

  it('are looked up among the cards there are now, in the columns the drop knew', async () => {
    const { answers, drops, groups } = openBoard();
    const under = drops.drop(['a'], 'done', 0, true);
    const came = column('later', 'b');
    const left = new Map([...cardById].filter(([id]) => id !== 'c'));
    const now = drops.shown([...groups, came], left);
    expect(now.map(({ cards }) => cards.map(({ id }) => id))).toEqual([['b'], ['a'], ['b']]);
    expect(now[2]).toBe(came);
    answers[0]?.resolve();
    await under;
  });
});
