/**
 * The board's cards are set once for what a drop shows, once for its answer and once for the change
 * told, however many it numbers anew (each set copies them all). A refused drop is taken back alone,
 * and the undo of one gives back what the server had before it, whatever became of the others.
 */
import { describe, expect, it, onTestFinished, vi } from 'vitest';

import { cardPlace } from '$lib/logic/wire.ts';
import { BackendError, type CardSummary } from '$lib/state/backend.ts';
import type { SeedTemplate } from '$lib/state/memory/seed.ts';

import { held, holdNext, type Held } from '../support/held.ts';
import { openFirstBoard, settle, setup, SMALL, STATUS } from './support.ts';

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

/** The drops the steps of a scene refuse: `0!` the first one. */
const refusedIn = (steps: string): number[] =>
  steps.split(', ').flatMap((step) => (step.endsWith('!') ? [Number.parseInt(step, 10)] : []));

/** A board whose backend does a move once it is let, and answers once let, or refuses it then. */
async function openHeld(refused: readonly number[], template = SMALL) {
  const made = setup([template]);
  let now = Date.now();
  // No two writes in one millisecond: a card's time is its version.
  made.world.now = () => (now += 1);
  const watch = made.backend.watchContainer.bind(made.backend);
  const news: { told?: Promise<void>; undone?: Promise<void> } = {};
  made.backend.watchContainer = (id, hear) =>
    watch(id, (change) => {
      if (news.told) void news.told.then(hear.bind(undefined, change));
      else hear(change);
    });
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
  const revert = backend.revertCards.bind(backend);
  backend.revertCards = async (...asked) => {
    const reverted = await revert(...asked);
    await news.undone;
    return reverted;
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
    /** `Beta Gamma > done 1`: to a column, at a place in it or as they are, by status or as named. */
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
    /** Does the drop undone last again: its move is the next turn. */
    redo: () => {
      const done = workspace.undo.redo().then(Boolean, () => false);
      drops.push(done);
      return done;
    },
    /** What is told of changes waits for `told`, and the answer of an undo for `undone`, if any. */
    news,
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

  it('has the board listened to until a while after the last answer', async () => {
    const { answer, backend, drop } = await openHeld([1]);
    const stop = vi.fn();
    const watch = vi.spyOn(backend, 'watchContainer').mockReturnValue(stop);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    onTestFinished(() => void vi.useRealTimers());
    for (const step of ['Alpha > done 0', 'Beta > done 1', 'Gamma > done 2']) drop(step);
    for (const no of [0, 1, 2]) {
      vi.advanceTimersByTime(60_000);
      await answer(no);
    }
    vi.advanceTimersByTime(1000);
    drop('Alpha > todo 0');
    vi.advanceTimersByTime(60_000);
    expect(stop).not.toHaveBeenCalled();
    await answer(3);
    vi.advanceTimersByTime(60_000);
    expect([watch, stop].map(({ mock }) => mock.calls.length)).toEqual([1, 1]);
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

  it('is told apart from one that the server did, as one that moves nothing is', async () => {
    const { board, drop: dropped, report } = await openHeld([]);
    const alpha = dropped('Alpha > todo 0');
    for (const drop of [alpha, { ...alpha, cardIds: [] }, { ...alpha, viewId: 'none' }]) {
      expect(await board.dropCards(drop)).toBe(false);
    }
    expect(report).not.toHaveBeenCalled();
  });
});

describe('the undo of a drop', () => {
  // `b > done 3` is a drop, `0.` the server doing the first one, `0` its answer, `0!` its refusal.
  it.each([
    [
      'one done again below a refused one',
      'a D todo, b H doing, c L done, d P done',
      'a > done 2, b > done 3, b > doing 0, 0!, 1, 2',
    ],
    [
      'two refused ones, the other made over the first',
      'a F todo, b V done, c k todo',
      'a > todo 0, c > done 0, c > done 3, 0!, 1!, 2',
    ],
    [
      'a refused one that numbered its card anew',
      'a V todo, b V done, c V doing',
      'a > todo 2, b > done 0, 0!, 1',
    ],
    ['one given another place', 'a F todo, b V doing, c k todo', 'c > done 0, c > todo 3, 0, 1'],
    [
      'two of its card, the first given another place',
      'a F todo, b V todo, c k doing',
      'c > done 0, c > todo 3, c > done 3, 0, 1, 2',
    ],
    [
      'answers in another order than the drops',
      'a V doing, b V doing, c V todo, d V done',
      'b > todo 2, a > todo 1, 1, c > doing 0, 0, 2',
    ],
    [
      'the answer of a later one, over the place of an earlier',
      'a V done, b V done, c V doing',
      'a > done 1, c > done 3, b > doing 1, 1, 0, 2',
    ],
    [
      'an answer that came after the next drop of its card',
      'a F done, b V done, c k done',
      'c > done 1, c > doing 2, 0, c > todo 1, 1, 2',
    ],
    [
      'two of its card that the server did the other way round',
      'a V doing, b V done, c V doing',
      'a > todo, a > todo 0, b > done 3, b > doing, 2., 0, 2, 1, 3',
    ],
    [
      'one that showed no other order',
      'a D doing, b H done, c L doing, d P done, e T doing',
      'd c > doing 0, 0, e > todo 0, 1',
    ],
    [
      'two of its card that the server did first, the other without a place',
      'a F done, b V doing, c k todo',
      'b > doing 1, b > done 0, 1, b > doing, 2, 0, b > todo 2, 3',
    ],
    ['one by another view', 'a F todo, b V todo, c k doing', 'a > done 0 stage, a > doing 1, 0, 1'],
    [
      'answers in another order than the server did them in',
      'a F doing, b V todo, c k todo',
      'a > todo 2, a > todo 1, 1., a > done 0, 0, 1, 2',
    ],
    [
      'a refused one, its card numbered anew by another between',
      'a V todo, b V done, c V todo, d V doing, e V todo',
      'b > todo 3, e > todo 1, b > todo 1, 1., 2, d > done 3, 3., 1, 0!, 3',
    ],
  ])('gives back what the server had before it, after %s', async (_, cards, steps) => {
    const refused = refusedIn(steps);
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

  // `~a K doing done` is another's change of a: its place, status and stage, `-` for one left,
  // and `=` for the place the board shows it at. `*a done` is the reader's, of its status,
  // `*a done held` one that waits for its refusal, `refuse`. `slow` has an undo answered at `undone`.
  it.each([
    ['told before the answer', 'a > done 0, ~a K doing, news, 0', 'a K doing'],
    ['after a refused one', 'a > doing 0, ~a - doing, news, a > done 0, 0!, 1', 'a U doing'],
    ['before a refused one', 'a > doing 0, ~a - doing, news, a > done 0, 1, 0!', 'a U doing'],
    ['where a refused one has it', 'a > done 1, ~a = -, news, a > todo 0, 0!, 1', 'a c todo'],
    ['told after the answer', 'a > done 0, ~a K doing, 0, news', 'a K doing'],
    ['read again before the answer', 'a > done 0, ~a K doing, read, 0', 'a K doing'],
    ['before a refusal', 'a > done 0, b > todo, ~a K doing, read, 1!, 0., read, 0', 'a K doing'],
    ['told out of turn', 'a > done 0, ~a K doing, ~a M doing, read, 0, news', 'a M doing'],
    ['between two', 'a > done 1, 0., ~a K todo, a > doing 0, 1, 0, news', 'a U todo'],
    ['of another value', 'a > done 0, a > doing 0, 1., ~a - - done, 0, 1, news', 'a U todo done'],
    ['but one without a place', 'a > done, a > todo 1, a > doing 1, 2, 0, 1, news', 'a U todo'],
    ['to another column', 'a > done 0, a > doing 0, 1., ~a - todo, 0, 1, news', 'a c todo'],
    ['by another control', 'a > doing 0, 0., *a done, a > todo 0, 0, 1, undo', 'a c done'],
    [
      'under a write',
      'c > todo, *a doing, read, *a done held, a > todo, news, 0!, refuse, 1, undo',
      'a U doing',
    ],
    ['by a refused write', 'a > done 0, a > doing, *a todo held, 0!, refuse, 1!', 'a U todo'],
    ['since, to a place it left', 'a > done 0, 0, ~a x -, news, undo', 'a x todo'],
    ['of a card that was in its column', 'a b > done 0, 0, ~b - doing, news, undo', 'b V doing'],
    ['not told, where it gave no place', '~a K -, a > done, 0, undo, news', 'a K todo'],
    ['but an earlier one, answered later', 'a > done 1, 0., a > doing 0, 1, undo, 0', 'a c done'],
    ['or a refusal after it was asked for', 'a > done 1, a > todo 0, 1, undo, 0!', 'a U todo'],
    [
      'over one done again below a refused one',
      'a > done 1, c > done 2, 0!, 1., ~c K todo, news, c > doing 0, 1, 2, undo',
      'c K todo',
    ],
    ['with a later one redone', 'a > doing, a > done, 1, 0, undo, redo, 2, undo, undo', 'a U todo'],
    ['with the first redone', 'a > doing, a > todo, 0, 1, undo, undo, redo, 2, undo', 'a U todo'],
    ['an undo overtaken', 'a > doing, 0, slow, undo, a > done, 1, undone, undo, news', 'a U todo'],
    [
      'when one is refused as it is done again',
      'a > doing, a > done, 1, 0, undo, redo, 2!, redo, 3, undo, undo',
      'a U todo',
    ],
  ])('leaves what no drop did, %s', async (_, steps, left) => {
    const cards = 'a U todo, b V done, c k doing';
    const scene = await openHeld(refusedIn(steps), boardOf(cards));
    const { board, cardOf } = scene;
    const { undo } = board.workspace;
    const [waiting, slow] = [held<undefined>(), held<undefined>()];
    scene.news.told = waiting.promise;
    const undone: Promise<unknown>[] = [];
    const refused: { write?: Held<CardSummary> } = {};
    for (const step of steps.split(', ')) {
      const [title = '', order = '-', status = '-', stage = '-'] = step.slice(1).split(' ');
      const no = Number.parseInt(step, 10);
      if (step.startsWith('~')) {
        const given = Object.entries({ [STATUS]: status, stage }).filter(([, to]) => to !== '-');
        const { id } = cardOf(title);
        const item = { cardId: id, updatedProperties: Object.fromEntries(given) };
        const place = order === '=' ? (cardPlace(cardOf(title)) ?? '') : order;
        const changed = place === '-' ? item : { ...item, order: place };
        await scene.other.revertCards(board.boardId, [changed]);
      } else if (step.startsWith('*')) {
        if (status === 'held') refused.write = holdNext(vi.spyOn(scene.backend, 'patchCard'));
        void board.setCardProperty(cardOf(title).id, STATUS, order);
      } else if (step === 'refuse') refused.write?.refuse(new BackendError(403));
      else if (step === 'news') waiting.answer(undefined);
      else if (step === 'slow') scene.news.undone = slow.promise;
      else if (step === 'undone') slow.answer(undefined);
      else if (step === 'undo') undone.push(undo.undo());
      else if (step === 'redo') undone.push(scene.redo());
      else if (step === 'read') await board.refresh();
      else if (step.includes('>')) scene.drop(step);
      else if (step.endsWith('.')) await scene.serve(no);
      else expect(await scene.answer(no)).toBe(!step.endsWith('!'));
      if (/^[a-z]+$/u.test(step)) await settle();
    }
    await Promise.all(undone);
    while (undone.length === 0 && undo.canUndo) await undo.undo();
    const all = cards.split(', ').map((card) => (card.startsWith(left.charAt(0)) ? left : card));
    expect([await scene.stored(), scene.shown()]).toEqual([all, all]);
  });
});
