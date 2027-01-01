/**
 * A drop that numbers the board anew is answered with every card it
 * renumbered, and the change is told of all of them: the board's cards are
 * set once for what the drop shows at once, once for the answer and once for
 * the change told, however many cards each names (each set copies them all).
 * A drop that is refused is taken back alone: what the board was given since stays. The undo
 * of one gives back what the server had before it, whatever became of those before.
 */
import { describe, expect, it, vi } from 'vitest';

import { cardPlace } from '$lib/logic/wire.ts';
import { BackendError, type CardSummary } from '$lib/state/backend.ts';
import type { SeedTemplate } from '$lib/state/memory/seed.ts';

import { held, holdNext } from '../support/held.ts';
import { openFirstBoard, setup, SMALL, STATUS } from './support.ts';

/** SMALL with its three cards at the same place: a card dropped between two of them numbers the board. */
const TIED: SeedTemplate = {
  ...SMALL,
  key: 'tied',
  cards: SMALL.cards.map((card) => ({
    ...card,
    fields: { ...card.fields, order: 'V', properties: { [STATUS]: 'todo' } },
  })),
};

/** SMALL with a second property of the same options, `stage`, and a view by it. */
const STAGED: SeedTemplate = {
  ...SMALL,
  board: {
    ...SMALL.board,
    cardProperties: SMALL.board.cardProperties.flatMap((property) =>
      property.id === STATUS ? [property, { ...property, id: 'stage' }] : property,
    ),
  },
  views: SMALL.views.flatMap((view) => [
    view,
    { ...view, id: 'w', fields: { ...view.fields, groupBy: 'stage' } },
  ]),
};

/** STAGED with these cards: `a D todo` is one titled a, at the place D, in "To do". */
const boardOf = (cards: string): SeedTemplate => ({
  ...STAGED,
  cards: cards.split(', ').map((card, at) => {
    const [title = '', order = '', status = ''] = card.split(' ');
    const fields = { icon: '', isTemplate: false, order, properties: { [STATUS]: status } };
    return { id: `c${at}`, title, fields, body: null };
  }),
});

describe('a drop that numbers the board anew', () => {
  it('sets the board’s cards once at the drop, the answer and the change told, and is undone', async () => {
    const { board, workspace } = await openFirstBoard(setup([TIED]));
    const view = board.views[0];
    const [first, second, third] = [...board.realCards].sort((a, b) => (a.id < b.id ? -1 : 1));
    if (!view || !first || !second || !third) throw new Error('missing view or cards');
    const set = vi.spyOn(board, 'cards', 'set');

    const drop = { viewId: view.id, cardIds: [third.id], optionId: 'todo', index: 1 };
    expect(await board.dropCards(drop)).toBe(true);
    expect(set).toHaveBeenCalledTimes(3);
    const place = (id: string): string => cardPlace(board.card(id) ?? first) ?? '';
    expect(place(first.id) < place(third.id)).toBe(true);
    expect(place(third.id) < place(second.id)).toBe(true);

    await workspace.undoLast();
    for (const card of [first, second, third]) expect(place(card.id)).toBe('V');
    set.mockRestore();
  });
});

/** A board whose backend does a move once it is let, and answers once let, or refuses it then. */
async function openHeld(refused: readonly number[], template = SMALL) {
  const made = setup([template]);
  let now = Date.now();
  // No two writes in one millisecond: a card's time is its version.
  made.world.now = () => (now += 1);
  const { backend, board, other, workspace } = await openFirstBoard(made);
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  const move = backend.moveViewCards.bind(backend);
  const turns: { serve: () => Promise<unknown>; tell: () => void }[] = [];
  backend.moveViewCards = (...asked) => {
    const { promise, answer, refuse } = held<Awaited<ReturnType<typeof move>>>();
    const no = turns.length;
    let done: ReturnType<typeof move> | undefined;
    const serve = () => (done ??= move(...asked));
    const tell = () => {
      if (refused.includes(no)) refuse(new Error('refused'));
      else void serve().then(answer, refuse);
    };
    turns.push({ serve, tell });
    return promise;
  };
  const cardOf = (title: string) => {
    const card = board.cards.find((one) => one.title === title);
    if (!card) throw new Error(`the board has no card ${title}`);
    return card;
  };
  const drops: Promise<boolean>[] = [];
  /** Each card with its place and its columns, as the board has it, or as the server does. */
  const told = (cards: readonly CardSummary[]) =>
    cards
      .map((card) => {
        const columns = [STATUS, 'stage'].map((by) => card.fields.properties[by]);
        const named = columns.filter((column) => typeof column === 'string');
        return [card.title, cardPlace(card), ...named].join(' ');
      })
      .sort();
  return {
    backend,
    board,
    cardOf,
    /**
     * `Beta Gamma > done 1`: these cards go to a column, at a place in it, by their status or as
     * named; with no place, where they are in the order.
     */
    drop: (asked: string) => {
      const [titles = '', to = ''] = asked.split(' > ');
      const [optionId = '', index, by = STATUS] = to.split(' ');
      const viewId = board.views.find(({ fields }) => fields.groupBy === by)?.id ?? '';
      const cardIds = titles.split(' ').map((title) => cardOf(title).id);
      const at = index === undefined ? {} : { index: Number(index) };
      const drop = { viewId, cardIds, optionId, ...at };
      drops.push(board.dropCards(drop));
      return drop;
    },
    /** The server does a drop, and its answer is under way until it is let. */
    serve: (no: number) => turns[no]?.serve(),
    answer: (no: number) => (turns[no]?.tell(), drops[no]),
    other,
    report,
    shown: () => told(board.realCards),
    stored: async () => told(await backend.cards(board.boardId)),
  };
}

describe('a drop under way', () => {
  it.each([
    ['alone', ''],
    ['with a refused one over them', 'Alpha > done 0'],
  ])('takes back the numbers the server had no need to give, %s', async (_, later) => {
    const { answer, backend, board, cardOf, drop, shown, stored } = await openHeld([1], TIED);
    drop('Gamma > todo 1');
    if (later) drop(later);
    expect(shown()).not.toContain('Alpha V todo');
    // There is room below `Alpha` by the time the server does it.
    await backend.revertCards(board.boardId, [{ cardId: cardOf('Beta').id, order: 'W' }]);
    await answer(0);
    await answer(1);
    expect(shown()).toContain('Alpha V todo');
    expect(shown()).toEqual(await stored());
  });

  it('takes those numbers back in the one write of its answer', async () => {
    const { answer, backend, board, cardOf, drop, shown } = await openHeld([], TIED);
    drop('Gamma > todo 1');
    await backend.revertCards(board.boardId, [{ cardId: cardOf('Beta').id, order: 'W' }]);
    const set = vi.spyOn(board, 'cards', 'set');
    await answer(0);
    expect(shown()).toContain('Alpha V todo');
    // One for the answer, and one for the change told of it.
    expect(set).toHaveBeenCalledTimes(2);
  });

  it('takes them back while the cards are written, and keeps nothing of a refused title', async () => {
    const { answer, backend, board, cardOf, drop, shown, stored } = await openHeld([], TIED);
    drop('Gamma > todo 1');
    await backend.revertCards(board.boardId, [{ cardId: cardOf('Beta').id, order: 'W' }]);
    const patch = vi.spyOn(backend, 'patchCard');
    const writes = ['Alpha', 'Gamma'].map((title) => {
      const write = holdNext(patch);
      return { write, done: board.setCardTitle(cardOf(title).id, 'New') };
    });
    const set = vi.spyOn(board, 'cards', 'set');
    await answer(0);
    expect(shown()).toContain('New V todo');
    expect(set).toHaveBeenCalledOnce();
    for (const { write } of writes) write.refuse(new BackendError(403));
    await Promise.all(writes.map(({ done }) => done));
    expect(shown()).toEqual(await stored());
  });

  it('is not taken for shown once its card is given a value of another property', async () => {
    const { board, cardOf, drop } = await openHeld([], STAGED);
    const beta = cardOf('Beta');
    const waiting = drop('Beta > doing 0');
    expect(board.showsDrop(waiting)).toBe(true);
    // Another's change of its title, read before the server did the drop.
    board.receiveCard({ ...beta, updatedAt: beta.updatedAt + 1 });
    expect(board.showsDrop(waiting)).toBe(false);
    expect(board.showsDrop(drop('Beta > done 0 stage'))).toBe(true);
    expect(board.showsDrop(waiting)).toBe(false);
  });
});

describe('a drop that is refused', () => {
  it.each([
    ['is under way', [0, 1]],
    ['was answered before', [1, 0]],
  ])('is taken back alone where a later one %s', async (_, turns) => {
    const { answer, board, cardOf, drop, report, shown, stored } = await openHeld([0]);
    drop('Alpha > done 0');
    drop('Beta > done 1');
    const gamma = cardOf('Gamma');
    board.receiveCard({ ...gamma, title: 'Delta', updatedAt: gamma.updatedAt + 1 });
    for (const no of turns) {
      expect(await answer(no)).toBe(no === 1);
      expect(shown()).toEqual([
        turns.indexOf(0) <= turns.indexOf(no)
          ? 'Alpha V todo'
          : expect.stringMatching(/^Alpha .* done$/),
        expect.stringMatching(/^Beta .* done$/),
        'Delta X doing',
      ]);
    }
    expect(report).toHaveBeenCalledExactlyOnceWith('save', new Error('refused'));
    expect(shown()).toEqual((await stored()).map((card) => card.replace('Gamma', 'Delta')));
  });

  it.each([[[0, 1]], [[1, 0]]])(
    'leaves a card two of them moved as it was, answered %j',
    async (turns) => {
      const { answer, board, cardOf, drop, shown } = await openHeld([0, 1]);
      const { [STATUS]: _, ...none } = cardOf('Beta').fields.properties;
      const beta = { ...cardOf('Beta'), fields: { ...cardOf('Beta').fields, properties: none } };
      board.receiveCard(beta);
      const before = shown();
      drop('Beta > doing 0');
      drop('Beta > done 0');
      for (const no of turns) expect(await answer(no)).toBe(false);
      expect(shown()).toEqual(before);
      expect(cardOf('Beta').fields.properties).toEqual(none);
    },
  );

  it('leaves the number it gave to the card the server gave it to since', async () => {
    const { answer, drop, shown, stored } = await openHeld([0], TIED);
    drop('Gamma > todo 1');
    drop('Beta > todo 1');
    expect([await answer(1), await answer(0)]).toEqual([true, false]);
    expect(shown()).toEqual(await stored());
  });

  it('leaves a card of a later one where another put it since', async () => {
    const { answer, board, cardOf, drop, shown } = await openHeld([0]);
    drop('Alpha > done 0');
    drop('Beta Gamma > done 1');
    const { fields, ...gamma } = cardOf('Gamma');
    const moved = { ...fields, order: 'Z', properties: { [STATUS]: 'todo' } };
    // After the server did the later drop, whose answer is still on its way.
    board.receiveCard({ ...gamma, fields: moved, updatedAt: Date.now() + 60_000 });
    for (const no of [0, 1]) {
      await answer(no);
      expect(shown()).toContain('Gamma Z todo');
    }
  });

  it.each([
    [[0], 'Alpha > doing 0, Alpha > done 0', [0, 1]],
    [[0], 'Alpha > doing 0, Alpha > done 0', [1, 0]],
    [[0, 1], 'Alpha > doing 0, Alpha > done 0, Alpha > doing 0', [2, 0, 1]],
    // Out of every column, and then given a stage where it had none.
    [[0], 'Alpha >  0, Alpha > done 0 stage', [1, 0]],
    // The later one leaves the order as it is shown, and not as the server has it.
    [[0], 'Beta > doing 1, Gamma > todo 1', [1, 0]],
  ])('is not what the undo of a later one gives back: %j of %s', async (refused, steps, turns) => {
    const { answer, board, drop, shown, stored } = await openHeld(refused, STAGED);
    const before = await stored();
    for (const step of steps.split(', ')) drop(step);
    for (const no of turns) await answer(no);
    expect(await stored()).not.toEqual(before);
    await board.workspace.undoLast();
    expect([await stored(), shown()]).toEqual([before, before]);
  });

  it.each([[[0, 1]], [[1, 0]]])(
    'leaves the undo of a later one what another saved between them, answered %j',
    async (turns) => {
      const { answer, board, cardOf, drop, other, shown, stored } = await openHeld([0]);
      const { id, updatedAt } = cardOf('Alpha');
      drop('Alpha > doing 0');
      const doing = { updatedProperties: { [STATUS]: 'doing' } };
      board.receiveCard(await other.patchCard(board.boardId, id, doing));
      expect(cardOf('Alpha').updatedAt).toBeGreaterThan(updatedAt);
      const saved = await stored();
      drop('Alpha > done 0');
      for (const no of turns) expect(await answer(no)).toBe(no === 1);
      expect(await stored()).not.toEqual(saved);
      await board.workspace.undoLast();
      expect([await stored(), shown()]).toEqual([saved, saved]);
    },
  );

  it('leaves the undo of a later one the place another gave between them', async () => {
    const cards = boardOf('a D todo, b H doing, c L done, d P done');
    const { answer, board, cardOf, drop, other, shown, stored } = await openHeld([0, 1], cards);
    drop('a > done 2');
    drop('b > done 3');
    // Another puts it where the board has it by the drop before, which is done again after.
    const order = cardPlace(cardOf('b')) ?? '';
    const saved = await other.revertCards(board.boardId, [{ cardId: cardOf('b').id, order }]);
    board.receiveCards(saved.cards);
    const before = await stored();
    drop('b > todo 0');
    for (const no of [0, 1, 2]) expect(await answer(no)).toBe(no === 2);
    await board.workspace.undoLast();
    expect([await stored(), shown()]).toEqual([before, before]);
  });

  it('is told apart from one that the server did, as one that moves nothing is', async () => {
    const { board, cardOf, report } = await openHeld([]);
    const [view] = board.views;
    const alpha = {
      viewId: view?.id ?? '',
      cardIds: [cardOf('Alpha').id],
      optionId: 'todo',
      index: 0,
    };
    for (const drop of [alpha, { ...alpha, cardIds: [] }, { ...alpha, viewId: 'none' }]) {
      expect(await board.dropCards(drop)).toBe(false);
    }
    expect(report).not.toHaveBeenCalled();
  });
});

describe('the undo of a drop', () => {
  // `b > done 3` is a drop, `0.` the server doing the first one, and `0` its answer.
  it.each([
    [
      'one done again below a refused one',
      [0],
      'a D todo, b H doing, c L done, d P done',
      'a > done 2, b > done 3, b > doing 0, 0, 1, 2',
    ],
    [
      'two refused ones, the other made over the first',
      [0, 1],
      'a F todo, b V done, c k todo',
      'a > todo 0, c > done 0, c > done 3, 0, 1, 2',
    ],
    [
      'a refused one that numbered its card anew',
      [0],
      'a V todo, b V done, c V doing',
      'a > todo 2, b > done 0, 0, 1',
    ],
    [
      'one the server gave another place',
      [],
      'a F todo, b V doing, c k todo',
      'c > done 0, c > todo 3, 0, 1',
    ],
    [
      'two of its card, the first given another place',
      [],
      'a F todo, b V todo, c k doing',
      'c > done 0, c > todo 3, c > done 3, 0, 1, 2',
    ],
    [
      'answers in another order than the drops',
      [],
      'a V doing, b V doing, c V todo, d V done',
      'b > todo 2, a > todo 1, 1, c > doing 0, 0, 2',
    ],
    [
      'the answer of a later one, over the place of an earlier',
      [],
      'a V done, b V done, c V doing',
      'a > done 1, c > done 3, b > doing 1, 1, 0, 2',
    ],
    [
      'a refused one under two of its card, the first answered before',
      [0],
      'a V todo, b V done, c V doing',
      'a > todo 1, a > doing 2, a > todo 0, 1, 0, 2',
    ],
    [
      'it, two before it refused only then',
      [0, 1],
      'a F todo, b V done, c k todo',
      'a > done 2, b > todo 1, c > done 3, 2, 0, 1',
    ],
    [
      'an answer that came after the next drop of its card',
      [],
      'a F done, b V done, c k done',
      'c > done 1, c > doing 2, 0, c > todo 1, 1, 2',
    ],
    [
      'two of its card that the server did the other way round',
      [],
      'a V doing, b V todo, c V doing',
      'a > doing 0, a > done 1, 1, a > todo, 0, 2',
    ],
    [
      'one that gave no place, done after one that did',
      [],
      'a V todo, b V todo, c V done',
      'a > doing, b > done 0, b > todo 1, 1, 0, 2',
    ],
    [
      'one of its card by another property',
      [],
      'a F todo, b V todo, c k doing',
      'a > done 0 stage, a > doing 1, 0, 1',
    ],
    [
      'answers in another order than the server did them in',
      [],
      'a F doing, b V todo, c k todo',
      'a > todo 2, a > todo 1, 1., a > done 0, 0, 1, 2',
    ],
    [
      'refused ones under a drop of the same card, answered first',
      [0, 1],
      'a V todo, b V todo, c V doing, d V todo',
      'a c > todo 0, d > doing 1, a > doing 1, 2, 0, 1',
    ],
    [
      'a refused one under two of its card, one of them without a place',
      [0],
      'a F done, b V doing, c k doing',
      'a > todo 2, a > done, a > todo 1, 0, 1, 2',
    ],
    [
      'a refused one, its card numbered anew by another between',
      [0],
      'a V todo, b V done, c V todo, d V doing, e V todo',
      'b > todo 3, e > todo 1, b > todo 1, 1., 2, d > done 3, 3., 1, 0, 3',
    ],
  ])('gives back what the server had before it, after %s', async (_, refused, cards, steps) => {
    const { answer, board, drop, serve, shown, stored } = await openHeld(refused, boardOf(cards));
    const start = await stored();
    let before = start;
    let made = 0;
    for (const step of steps.split(', ')) {
      if (step.includes('>')) {
        drop(step);
        made += 1;
        continue;
      }
      const no = Number.parseInt(step, 10);
      const now = await stored();
      if (!refused.includes(no)) await serve(no);
      if ((await stored()).join() !== now.join()) before = now;
      if (!step.endsWith('.')) expect(await answer(no)).toBe(!refused.includes(no));
    }
    expect(await stored()).not.toEqual(before);
    await board.workspace.undoLast();
    expect([await stored(), shown()]).toEqual([before, before]);
    for (let left = made - refused.length - 1; left > 0; left -= 1)
      await board.workspace.undoLast();
    expect([await stored(), shown()]).toEqual([start, start]);
  });

  it('gives a place back also where the board showed no other order', async () => {
    const cards = boardOf('a D doing, b H done, c L doing, d P done, e T doing');
    const { answer, board, drop, shown, stored } = await openHeld([], cards);
    const before = await stored();
    for (const [no, step] of ['d c > doing 0', 'e > todo 0'].entries()) {
      drop(step);
      expect(await answer(no)).toBe(true);
    }
    for (let left = 2; left > 0; left -= 1) await board.workspace.undoLast();
    expect([await stored(), shown()]).toEqual([before, before]);
  });
});
