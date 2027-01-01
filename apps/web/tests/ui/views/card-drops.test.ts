/**
 * Cards dropped on a board while an earlier drop waits for the store to answer
 * (kanban/card-drops.svelte.ts): its columns keep what every drop did until the last is
 * answered, and none is done twice where the store shows it before it has the answer.
 */
import { describe, expect, it, vi } from 'vitest';

import { CardDrops } from '$lib/features/views/kanban/card-drops.svelte.ts';
import { cardLists } from '$lib/features/views/kanban/kanban.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import { orderBetween } from '$lib/logic/page-order.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { SeedTemplate } from '$lib/state/memory/seed.ts';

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
  const answers: { resolve: (done: boolean) => void; reject: (error: Error) => void }[] = [];
  const dropCards = vi.fn(
    () => new Promise<boolean>((resolve, reject) => answers.push({ resolve, reject })),
  );
  let groups = [column('todo', 'ab'), column('done', 'c')];
  const drops: CardDrops = new CardDrops(() => ({
    board: { dropCards, showsDrop: () => false } as unknown as BoardStore,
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
      answers[first]?.resolve(true);
      await under[first];
      expect([drops.settling, ...shown()]).toEqual([true, '', 'bca']);
      has('', 'bca');
      answers[last]?.resolve(true);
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
    answers[no]?.resolve(false);
    await under[no];
    expect([drops.settling, ...shown()]).toEqual([true, ...now]);
    // The store tells of a refusal itself: what it throws is its own fault, and no drop either.
    answers[other]?.reject(new Error('broken'));
    await expect(under[other]).rejects.toThrow('broken');
    expect([drops.settling, ...shown()]).toEqual([false, 'ab', 'c']);
  });

  it.each([
    ['another card', 'a', 'done', ['b', 'ca']],
    ['the same', 'b', 'hidden', ['ab', 'c']],
  ])('stay where the server put them, an earlier drop of %s waiting', async (_, card, to, now) => {
    const { answers, drops, shown } = openBoard();
    const waiting = drops.drop([card], 'done', 1, true);
    const under = drops.drop(['b'], to, 0, true);
    // Done, `b` is due another day: the server answers that it is to do.
    answers[1]?.resolve(true);
    await under;
    expect([drops.settling, ...shown()]).toEqual([true, ...now]);
    answers[0]?.resolve(false);
    await waiting;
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
    expect(drops.shown(groups(), byId(groups()))).toBe(groups());
    answers[0]?.resolve(true);
    await under;
  });
});

/**
 * A board of the store itself, its cards `a`, `b` and on with the places of `orders` in the
 * `columns`, or all in the one of who made them (`null`). The backend does the moves in their
 * turn, all but the one it refuses, no sooner than one of them is answered. The board hears of
 * them by the answers alone where it is not told (`isHeard`), as when its connection is lost.
 */
async function openStore(
  orders: string,
  refused?: number,
  columns: string | null = 'todo done done done',
  isHeard = true,
) {
  const cards = Array.from('abcd'.slice(0, orders.length), (id, at) => {
    const properties = { [STATUS]: columns?.split(' ')[at] ?? '' };
    const fields = { icon: '', isTemplate: false, order: orders.charAt(at), properties };
    return { id, title: id, body: null, fields };
  });
  const template = structuredClone<SeedTemplate>({ ...SMALL, cards });
  if (columns === null) {
    template.board.cardProperties.push({ id: 'by', name: 'By', type: 'createdBy', options: [] });
    Object.assign(template.views[0]?.fields ?? {}, { groupBy: 'by', visibleGroups: [] });
  }
  const made = setup([template]);
  const [maker = ''] = made.world.users.keys();
  for (const block of made.world.blocks.values()) block.createdBy = maker;
  // No two writes at one moment: the later version of a card is told by it.
  let now = Date.now();
  made.world.now = () => (now += 1);
  if (!isHeard) made.backend.watchContainer = () => () => undefined;
  const { backend, board } = await openFirstBoard(made);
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
        void Promise.allSettled(turns.slice(0, no).map((turn) => turn()));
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
  /** The cards of "To do", "Doing" and "Done" by title, and a dot while a drop waits. */
  const shown = () => {
    const columns = groups().slice(0, 3);
    const titles = columns.map(({ cards: all }) => all.map(({ title }) => title).join(''));
    return `${titles.join('|')}${drops.settling ? '.' : ''}`;
  };
  const cardOf = (title: string) => {
    const card = board.cards.find((one) => one.title === title);
    if (!card) throw new Error(`the board has no card ${title}`);
    return card;
  };
  /** `ab done 1`: these cards go to a column, to a place among its cards or to theirs by order. */
  const drop = (asked: string) => {
    const [titles = '', to = '', at] = asked.split(' ');
    const ids = Array.from(titles, (title) => cardOf(title).id);
    const place = at === undefined ? undefined : Number(at);
    under.push(drops.drop(ids, columns ? to : maker, place, columns !== null));
    return shown();
  };
  return {
    board,
    cardOf,
    /** Another's new card `x` comes in right above the one of that title. */
    comeIn: (title: string) => {
      const { fields, ...below } = cardOf(title);
      const column = stored().find(({ cards: all }) => all.some(({ id }) => id === below.id));
      const at = column?.cards.findIndex(({ id }) => id === below.id) ?? 0;
      const order = orderBetween(column?.cards[at - 1]?.fields.order, fields.order);
      board.receiveCard({ ...below, id: 'x', title: 'x', fields: { ...fields, order } });
      return shown();
    },
    drop,
    /** As a card that repeats is, which waits for what is being written of it, until it may go. */
    dropLate: (asked: string) => {
      const dropCards = board.dropCards.bind(board);
      let ready = (): void => undefined;
      const waited = new Promise<void>((resolve) => (ready = resolve));
      board.dropCards = (late) => waited.then(() => dropCards(late));
      const now = drop(asked);
      board.dropCards = dropCards;
      return { now, go: () => (ready(), waited.then(shown)) };
    },
    answer: async (...all: number[]) => {
      for (const no of all) answers[no]?.();
      await Promise.all(under.filter((_, no) => all.includes(no)));
      return shown();
    },
    shown,
  };
}

describe('a drop the store shows before it has the answer', () => {
  it.each<[name: string, orders: string, steps: string, refused?: string, columns?: string]>([
    ['the card above it was moved on', 'VWX', 'a done 1 > ||bac, b done 2 > ||acb'],
    ['that was within its column', 'VWX', 'b done 1 > a||cb, c done 1 > a||bc'],
    ['it had its place by order', 'VWX', 'c todo > ac||b, a todo 1 > ca||b'],
    ['it went back', 'VWX', 'a done > ||abc, a todo > a||bc'],
    ['it went back, below another', 'VWX', 'a done 0 > ||abc, a todo 0 > a||bc, c todo 0 > ca||b'],
    ['it went back first', 'VWXY', 'c done 0 > a||cbd, c done 1 > a||bcd, b done 2 > a||cdb'],
    ['it went on first', 'VWX', 'a doing > |a|bc, a done 1 > ||bac, b done 2 > ||acb'],
    [
      'it was dropped with another, and a third above them',
      'VWX',
      'ab done 0 > ||abc, c done 0 > ||cab',
    ],
    ['it was there, dropped with another', 'ZWXY', 'ca done 1 > ||bcad, b done 3 > ||cadb'],
    [
      'it is given the number of the one above it',
      'VWXX',
      'd doing 0 > a|d|bc, c doing 1 > a|dc|b',
    ],
    ['the earlier is refused', 'VWX', 'a done 1 > ||bac, b done 2 > ||acb', 'a||cb'],
    ['the one before its own is refused', 'VWX', 'a done > ||abc, a doing > |a|bc', '|a|bc'],
    // `a` and `b` have one number: nothing fits between them, and all are given another.
    ['one that numbered all anew is', 'WWX', 'c done 0 > a||cb, a doing > |a|cb', '|a|bc'],
    [
      'the one it was dropped below goes back, and the one above that was moved on',
      'VWXY',
      'd doing 0 > c|db|a, c doing 3 > |dbc|a, b done 0 > |dc|ba',
      '|cd|ba',
      'done doing todo doing',
    ],
    [
      'it was dropped with one that goes back for a moment',
      'VWX',
      'b todo 1 > cb|a|, bc doing 2 > |acb|',
      undefined,
      'doing done todo',
    ],
  ])('stays where it was dropped when %s', async (_, orders, steps, refused, columns) => {
    const dropped = steps.split(', ').map((step) => step.split(' > '));
    const last = dropped.at(-1)?.[1] ?? '';
    const card = dropped.at(-2)?.[0]?.charAt(0) ?? '';
    const turns = [...dropped.keys()];
    for (const turn of refused === undefined ? [turns, turns.toReversed()] : [turns]) {
      const { answer, board, comeIn, drop } = await openStore(
        orders,
        refused === undefined ? undefined : 0,
        columns,
      );
      for (const [asked = '', now] of dropped) expect(drop(asked)).toBe(`${now}.`);
      const { cards } = board;
      expect(comeIn(card)).toBe(`${last.replace(card, `x${card}`)}.`);
      board.cards = cards;
      for (const no of turn) {
        expect(await answer(no)).toBe(`${refused ?? last}${no === turn.at(-1) ? '' : '.'}`);
      }
    }
  });

  it('stays where it was dropped in a column that is no value of its cards', async () => {
    // As when the board was just opened: both wait until it joined.
    const opened = await openStore('VWX', undefined, null);
    const waiting = ['a by 1', 'b by 2'].map(opened.dropLate);
    expect(waiting.map(({ now }) => now)).toEqual(['bac.', 'acb.']);
    for (const { go } of waiting) await go();
    expect([opened.shown(), await opened.answer(1)]).toEqual(['acb.', 'acb.']);
    expect(await opened.answer(0)).toBe('acb');
    const { answer, drop } = await openStore('VWXY', undefined, null);
    expect(['d by 0', 'a by 2', 'b by 3'].map(drop)).toEqual(['dabc.', 'dbac.', 'dacb.']);
    expect([await answer(0), await answer(2), await answer(1)]).toEqual(['dacb.', 'dacb.', 'dacb']);
  });

  it('goes back when it is refused itself, and it alone', async () => {
    const { answer, drop } = await openStore('VWX', 1);
    drop('a done 1');
    expect(drop('b done 2')).toBe('||acb.');
    expect(await answer(1)).toBe('||bac.');
    expect(await answer(0)).toBe('||bac');
    // Also where all were given other numbers by then, and the store reads them again.
    const tied = await openStore('VVVV', 1);
    tied.drop('b todo 1');
    expect(tied.drop('a done 0')).toBe('b||acd.');
    expect(await tied.answer(1)).toBe('ab||cd.');
    expect(await tied.answer(0)).toBe('ab||cd');
  });

  it.each([
    ['moved on', 'VWXY', 'todo todo todo todo', 'a done 0, bc doing 0, b done 0', 'ad|c|b'],
    ['given a number', 'VVVV', 'doing done done todo', 'c todo 2, b done 2, a todo 1', 'da||cb'],
  ])('leaves a card the server has %s since, the first refused', async (...of) => {
    const [, orders, columns, steps, now] = of;
    const { answer, drop } = await openStore(orders, 0, columns, false);
    steps.split(', ').forEach(drop);
    // The answer to the last has come when that to the one before it does.
    expect([await answer(2), await answer(0), await answer(1)].at(-1)).toBe(now);
  });

  it('stays where it was dropped when the whole board is given other numbers', async () => {
    const { answer, cardOf, comeIn, drop, dropLate } = await openStore('VWXX');
    expect(drop('a done 1')).toBe('||bacd.');
    const number = cardOf('a').fields.order;
    // Nothing fits between `c` and `d`, and `a` was dropped below the card that goes there.
    expect(drop('b done 2')).toBe('||acbd.');
    expect(cardOf('a').fields.order).not.toBe(number);
    // Nor are the two done again for one after them that the store has yet to do.
    expect(comeIn('a')).toBe('||xacbd.');
    const { now, go } = dropLate('d todo');
    expect(now).toBe('d||xacb.');
    await go();
    expect(await answer(2)).toBe('d||xacb.');
    expect(await answer(1)).toBe('d||xacb.');
    expect(await answer(0)).toBe('d||xacb');
  });

  it('is shown until the store does it, also when its whole column is given other numbers', async () => {
    const { answer, drop, dropLate } = await openStore('VWXX');
    const { now, go } = dropLate('b done 1');
    expect(now).toBe('a||cbd.');
    expect(drop('a done 1')).toBe('||cabd.');
    expect(await go()).toBe('||cabd.');
    // The store does `b` last, and so puts it right below `c`.
    expect(await answer(0, 1)).toBe('||cbad');
  });

  it('is shown until the store does it, whatever number its card is given meanwhile', async () => {
    const { answer, board, cardOf, drop, dropLate, shown } = await openStore('WWX');
    expect(drop('a doing')).toBe('|a|bc.');
    const { now, go } = dropLate('a done 1');
    expect(now).toBe('||bac.');
    expect(drop('c done 0')).toBe('||cba.');
    const a = cardOf('a');
    expect(a.fields.order).not.toBe('W');
    // Another's write, which this board did not ask for.
    board.receiveCard({ ...a, fields: { ...a.fields, order: `${a.fields.order}V` } });
    expect(shown()).toBe('||cba.');
    expect(await go()).toBe('||cba.');
    expect(await answer(0, 1, 2)).toBe('||cba');
  });

  it('is shown until the store does it, also when its card gets its old number back', async () => {
    const { answer, drop, dropLate } = await openStore('VXX', 0);
    expect(drop('a done 1')).toBe('||bac.');
    const { now, go } = dropLate('b done 2');
    expect(now).toBe('||acb.');
    expect(await answer(0)).toBe('a||cb.');
    await go();
    expect(await answer(1)).toBe('a||cb');
  });
});
