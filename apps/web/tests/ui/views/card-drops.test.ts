/**
 * Cards dropped on a board while an earlier drop waits for the store to answer
 * (kanban/card-drops.svelte.ts): its columns keep what every drop did until the last is
 * answered, and none is done twice where the store shows it before it has the answer.
 */
import { describe, expect, it, vi } from 'vitest';

import { CardDrops } from '$lib/features/views/kanban/card-drops.svelte.ts';
import { cardLists } from '$lib/features/views/kanban/kanban.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { CardSummary } from '$lib/state/backend.ts';

import { openFirstBoard, setup, SMALL, STATUS } from '../../state/support.ts';

const column = (id: string, cardIds: string): BoardGroup => ({
  option: { id, label: id, color: 'default' },
  cards: Array.from(cardIds, (cardId) => {
    const fields = { order: cardId, properties: { [STATUS]: id } };
    return { id: cardId, fields } as unknown as Card;
  }),
});
const byId = (groups: readonly BoardGroup[]) =>
  new Map(groups.flatMap(({ cards }) => cards.map((card) => [card.id, card] as const)));

/** A board of two columns whose store is answered for by hand: the drops, in their turn. */
function openBoard() {
  const answers: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const dropCards = vi.fn(
    () => new Promise<void>((resolve, reject) => answers.push({ resolve, reject })),
  );
  let groups = [column('todo', 'ab'), column('done', 'c')];
  const board = {
    dropCards,
    groupingOf: () => ({ id: STATUS }),
    card: (id: string) => byId(groups).get(id),
  };
  const drops: CardDrops = new CardDrops(() => ({
    board: board as unknown as BoardStore,
    view: { id: 'v1' } as BoardView,
    selection: { has: () => false, clear: vi.fn() } as never,
    order: ['a', 'b', 'c', 'd'],
    lists: cardLists(drops.shown(groups, byId(groups))),
  }));
  /** The cards of the columns the store has now. */
  const has = (todo: string, done: string) => {
    groups = [column('todo', todo), column('done', done)];
  };
  const shown = () =>
    drops.shown(groups, byId(groups)).map(({ cards }) => cards.map(({ id }) => id).join(''));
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
      expect(drops.shown(groups(), byId(groups()))).toBe(groups());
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
    const [, , untouched] = drops.shown([...groups(), later], byId(groups()));
    expect(untouched).toBe(later);
    // Deleted meanwhile: in no column.
    has('', 'd');
    expect(shown()).toEqual(['', 'd']);
    answers[0]?.resolve();
    await under;
  });
});

/** A card goes to a column, `at` a place among its cards or where the view's order has it. */
type Drop = [title: string, to: string, at?: number];

/**
 * A board of the store itself, `a` in "To do" and `b` above `c` in "Done". The backend does
 * the moves in their turn, all but the one it refuses, no sooner than one of them is answered.
 */
async function openStore(refused?: number, orders = 'VWX') {
  const cards = Array.from('abc', (id, at) => {
    const properties = { [STATUS]: id === 'a' ? 'todo' : 'done' };
    const fields = { icon: '', isTemplate: false, order: orders.charAt(at), properties };
    return { id, title: id, body: null, fields };
  });
  const { backend, board } = await openFirstBoard(setup([{ ...SMALL, cards }]));
  const [view] = board.views;
  if (!view) throw new Error('the board has no view');
  const move = backend.moveViewCards.bind(backend);
  const turns: (() => ReturnType<typeof move>)[] = [];
  const answers: (() => void)[] = [];
  backend.moveViewCards = (...asked) => {
    const no = turns.length;
    let done: ReturnType<typeof move> | undefined;
    turns.push(
      () => (done ??= no === refused ? Promise.reject(new Error('refused')) : move(...asked)),
    );
    return new Promise((resolve, reject) =>
      answers.push(() => {
        for (const turn of turns.slice(0, no)) void turn();
        turns[no]?.().then(resolve, reject);
      }),
    );
  };
  const stored = () => board.groupsOf(view, board.cardsOf(view), () => '').visible;
  const groups = () => drops.shown(stored(), byId(stored()));
  const drops: CardDrops = new CardDrops(() => ({
    ...{ board, view, order: board.cardsOf(view).map(({ id }) => id), lists: cardLists(groups()) },
    selection: { has: () => false } as never,
  }));
  const under: Promise<void>[] = [];
  /** The titles of the columns "To do", "Doing" and "Done", and whether a drop waits. */
  const shown = () => [
    ...groups()
      .slice(0, 3)
      .map((group) => group.cards.map(({ title }) => title).join('')),
    drops.settling,
  ];
  return {
    board,
    drop: (...[title, to, at]: Drop) => {
      const id = board.cards.find((card) => card.title === title)?.id ?? '';
      under.push(drops.drop([id], to, at, true));
      return shown();
    },
    answer: async (no: number) => {
      answers[no]?.();
      await under[no];
      return shown();
    },
    shown,
  };
}

describe('a drop the store shows before it has the answer', () => {
  it.each<[string, Drop, string[], Drop, string[]]>([
    ['from another column', ['a', 'done', 1], ['', '', 'bac'], ['b', 'done', 2], ['', '', 'acb']],
    ['within its column', ['b', 'done', 1], ['a', '', 'cb'], ['c', 'done', 1], ['a', '', 'bc']],
    ['to its place by order', ['c', 'todo'], ['ac', '', 'b'], ['a', 'todo', 1], ['ca', '', 'b']],
  ])(
    'is not done again once the card above it was moved on, %s',
    async (_, first, once, second, both) => {
      for (const answered of [0, 1]) {
        const { answer, drop } = await openStore();
        expect(drop(...first)).toEqual([...once, true]);
        expect(drop(...second)).toEqual([...both, true]);
        expect(await answer(answered)).toEqual([...both, true]);
        expect(await answer(1 - answered)).toEqual([...both, false]);
      }
    },
  );

  it('is shown until the store does it, also when the board is numbered anew for another', async () => {
    // `a` and `b` have one number: nothing fits between them, and all are given another.
    const { answer, board, drop, shown } = await openStore(undefined, 'WWX');
    const dropCards = board.dropCards.bind(board);
    let ready = (): void => undefined;
    const waited = new Promise<void>((resolve) => (ready = resolve));
    // As a card that repeats does, which waits for what is being written of it.
    board.dropCards = (asked) => waited.then(() => dropCards(asked));
    expect(drop('a', 'done', 1)).toEqual(['', '', 'bac', true]);
    board.dropCards = dropCards;
    const number = () => board.cards.find(({ title }) => title === 'a')?.fields.order;
    expect(number()).toBe('W');
    expect(drop('c', 'done', 0)).toEqual(['', '', 'cba', true]);
    expect(number()).not.toBe('W');
    ready();
    await waited;
    await Promise.resolve();
    expect(shown()).toEqual(['', '', 'cba', true]);
    // The store asks for `c` first.
    await Promise.all([answer(0), answer(1)]);
    expect(shown()).toEqual(['', '', 'cba', false]);
  });

  it('leaves a card that comes in meanwhile where the store has it', async () => {
    const { answer, board, drop, shown } = await openStore();
    drop('a', 'done', 1);
    drop('b', 'done', 2);
    const a = board.cards.find(({ title }) => title === 'a');
    const fields = { ...a?.fields, order: `${a?.fields.order ?? ''}V` };
    board.receiveCard({ ...a, id: 'd', title: 'd', fields } as CardSummary);
    expect(shown()).toEqual(['', '', 'adcb', true]);
    await answer(0);
    expect(await answer(1)).toEqual(['', '', 'adcb', false]);
  });

  it.each([
    ['earlier', 0, ['a', '', 'cb']],
    ['later', 1, ['', '', 'bac']],
  ] as const)('goes back when the %s is refused, and it alone', async (_, refused, left) => {
    const { answer, drop } = await openStore(refused);
    drop('a', 'done', 1);
    drop('b', 'done', 2);
    expect(await answer(refused)).toEqual([...left, true]);
    expect(await answer(1 - refused)).toEqual([...left, false]);
  });

  it.each([
    ['on, and the earlier drop is refused', 'doing', ['', 'a', 'bc'], 0, 0],
    ['back, and that is answered first', 'todo', ['a', '', 'bc'], undefined, 1],
  ] as const)('leaves a card where its last drop took it: %s', async (_, to, last, refused, no) => {
    const { answer, drop } = await openStore(refused);
    expect(drop('a', 'done')).toEqual(['', '', 'abc', true]);
    expect(drop('a', to)).toEqual([...last, true]);
    expect(await answer(no)).toEqual([...last, true]);
    expect(await answer(1 - no)).toEqual([...last, false]);
  });
});
