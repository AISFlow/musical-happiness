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
  const { backend, board, workspace } = await openFirstBoard(setup([template]));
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
  /** Each card with its place and its column, as the board has it, or as the server does. */
  const told = (cards: readonly CardSummary[]) =>
    cards
      .map((card) => {
        const column = card.fields.properties[STATUS];
        return `${card.title} ${cardPlace(card)} ${typeof column === 'string' ? column : ''}`;
      })
      .sort();
  return {
    board,
    cardOf,
    drop: (title: string, optionId: string, index: number) => {
      const viewId = board.views[0]?.id ?? '';
      drops.push(board.dropCards({ viewId, cardIds: [cardOf(title).id], optionId, index }));
    },
    answer: (no: number) => (turns[no]?.(), drops[no]),
    report,
    shown: () => told(board.realCards),
    stored: async () => told(await backend.cards(board.boardId)),
  };
}

describe('a drop that is refused', () => {
  it.each([
    ['is under way', [0, 1]],
    ['was answered before', [1, 0]],
  ])('is taken back alone where a later one %s', async (_, turns) => {
    const { answer, board, cardOf, drop, report, shown, stored } = await openHeld([0]);
    drop('Alpha', 'done', 0);
    drop('Beta', 'done', 1);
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
      drop('Beta', 'doing', 0);
      drop('Beta', 'done', 0);
      for (const no of turns) expect(await answer(no)).toBe(false);
      expect(shown()).toEqual(before);
      expect(cardOf('Beta').fields.properties).toEqual(none);
    },
  );

  it('leaves the number it gave to the card the server gave it to since', async () => {
    const { answer, drop, shown, stored } = await openHeld([0], TIED);
    drop('Gamma', 'todo', 1);
    drop('Beta', 'todo', 1);
    expect([await answer(1), await answer(0)]).toEqual([true, false]);
    expect(shown()).toEqual(await stored());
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
