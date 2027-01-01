/**
 * A drop that numbers the board anew is answered with every card it
 * renumbered, and the change is told of all of them: the board's cards are
 * set once for what the drop shows at once, once for the answer and once for
 * the change told, however many cards each names (each set copies them all).
 * A drop that is refused is taken back alone: what the board was given since stays.
 */
import { describe, expect, it, vi } from 'vitest';

import { cardPlace } from '$lib/logic/wire.ts';
import type { CardSummary } from '$lib/state/backend.ts';
import type { SeedTemplate } from '$lib/state/memory/seed.ts';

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

/** A board whose backend does a move once its answer is let go, or refuses it then. */
async function openHeld(refused: readonly number[], template = SMALL) {
  const made = setup([template]);
  let now = Date.now();
  // No two writes in one millisecond: a card's time is its version.
  made.world.now = () => (now += 1);
  const { backend, board, other, workspace } = await openFirstBoard(made);
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  const move = backend.moveViewCards.bind(backend);
  const turns: (() => void)[] = [];
  backend.moveViewCards = async (...asked) => {
    const no = turns.length;
    await new Promise<void>((go) => turns.push(go));
    if (refused.includes(no)) throw new Error('refused');
    return move(...asked);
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
    /** `Beta Gamma > done 1`: these cards go to a column, at a place in it, by their status or as named. */
    drop: (asked: string) => {
      const [titles = '', to = ''] = asked.split(' > ');
      const [optionId = '', index, by = STATUS] = to.split(' ');
      const viewId = board.views.find(({ fields }) => fields.groupBy === by)?.id ?? '';
      const cardIds = titles.split(' ').map((title) => cardOf(title).id);
      const drop = { viewId, cardIds, optionId, index: Number(index) };
      drops.push(board.dropCards(drop));
      return drop;
    },
    answer: (no: number) => (turns[no]?.(), drops[no]),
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
