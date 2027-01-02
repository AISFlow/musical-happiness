/**
 * Drops that keep coming, none of the two seconds without one in which all of them are forgotten:
 * an old one goes alone, once no undo that is still to come is found by what it was answered with.
 * None goes while a drop waits to be sent, or an undo for its answer.
 */
import { setImmediate } from 'node:timers/promises';

import { beforeEach, expect, it, onTestFinished, vi } from 'vitest';

import type { CardMovesOutput, CardRevertOutput, CardSummary } from '$lib/state/backend.ts';

import { held, holdNext, type Held } from '../support/held.ts';
import { openFirstBoard, setup, SMALL, STATUS, type Setup } from './support.ts';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
  onTestFinished(() => void vi.useRealTimers());
});

/** Has `Alpha` come due again once it is done: dropped there, it waits for its other writes. */
async function advancing({ backend, world }: Setup) {
  const alpha = [...world.blocks.values()].find((block) => block.title === 'Alpha');
  if (!alpha) throw new Error('the seed has no card Alpha');
  const { containerId, id } = alpha;
  await backend.patchContainer(containerId, {
    updatedCardProperties: [{ id: 'due', name: 'Due', type: 'date', options: [] }],
    doneWhen: { kind: 'option', propertyId: STATUS, optionIds: ['done'] },
    dueDatePropertyId: 'due',
  });
  await backend.patchCard(containerId, id, {
    updatedProperties: { due: { from: '2099-01-31' } },
    recurrence: { every: 1, unit: 'month', anchor: 'due', mode: 'advance_due' },
  });
}

/**
 * A board whose moves are done and answered as they are let (`0.`, then `0`, or refused, `0!`),
 * with the other steps of a scene. What is told of changes comes at `news`, or at its end.
 */
async function opened(before?: (made: Setup) => Promise<void>, template = SMALL) {
  const made = setup([template]);
  await before?.(made);
  const news = held<undefined>();
  const watch = made.backend.watchContainer.bind(made.backend);
  made.backend.watchContainer = (id, hear) =>
    watch(id, (change) => void news.promise.then(hear.bind(undefined, change)));
  const { backend, board, workspace } = await openFirstBoard(made);
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  const move = backend.moveViewCards.bind(backend);
  const turns: {
    serve: () => Promise<CardMovesOutput>;
    tell: () => Promise<void>;
    refuse: () => void;
  }[] = [];
  backend.moveViewCards = (...asked) => {
    const { promise, answer, refuse } = held<CardMovesOutput>();
    let done: Promise<CardMovesOutput> | undefined;
    const serve = () => (done ??= move(...asked));
    turns.push({
      serve,
      tell: async () => {
        answer(await serve());
      },
      refuse: () => {
        refuse(new Error('refused'));
      },
    });
    return promise;
  };
  const turn = (no: number) => {
    const asked = turns[no];
    if (!asked) throw new Error(`the server was not asked for a move ${no}`);
    return asked;
  };
  const cardsOf = (titles: string) =>
    titles.split('+').map((title) => {
      const card = board.cards.find((one) => one.title === title);
      if (!card) throw new Error(`the board has no card ${title}`);
      return card;
    });
  const columns = (cards: readonly CardSummary[] = board.cards) =>
    cards.map(({ title, fields }) => [title, fields.properties[STATUS]]);
  /** To a column, `Alpha+Beta done`, and where it says so to a place in it, `Alpha done 1`. */
  const drop = (titles: string, optionId: string, index?: string) => {
    const cardIds = cardsOf(titles).map(({ id }) => id);
    const at = index === undefined ? {} : { index: Number(index) };
    return board.dropCards({ viewId: board.views[0]?.id ?? '', cardIds, optionId, ...at });
  };
  /** Undoes all, and has the board and the server say what they have, once all news is told. */
  const undone = async () => {
    while (workspace.undo.canUndo) {
      vi.advanceTimersByTime(1);
      await workspace.undoLast();
    }
    const shown = columns();
    news.answer(undefined);
    await setImmediate();
    return [shown, columns(), columns(await backend.cards(board.boardId))];
  };
  return { ...made, board, cardsOf, columns, drop, news, report, turn, turns, undone };
}

type Scene = Awaited<ReturnType<typeof opened>>;

/**
 * Plays a scene. `+3` is three seconds without a word. `title` writes that of `Alpha`, which is
 * stored at `titled`. At `theirs` somebody else puts `Alpha` in "Done". At `waits` the server was not asked for the drop made last. The server does an `undo` at once, and answers it at `undone`.
 */
async function play(scene: Scene, steps: string) {
  const { backend, board, cardsOf, drop, news, other, turn, turns, workspace } = scene;
  const undoing: Held<undefined>[] = [];
  const revert = backend.revertCards.bind(backend);
  backend.revertCards = async (...asked): Promise<CardRevertOutput> => {
    const reverted = await revert(...asked);
    await undoing.at(-1)?.promise;
    return reverted;
  };
  const patch = backend.patchCard.bind(backend);
  let titled: (() => Promise<void>) | undefined;
  for (const step of steps.split(', ')) {
    vi.advanceTimersByTime(1);
    const [what = '', optionId, index] = step.split(' ');
    const no = Number.parseInt(what, 10);
    if (optionId) void drop(what, optionId, index);
    else if (what === 'waits') expect(turns).toHaveLength(0);
    else if (what.startsWith('+')) vi.advanceTimersByTime(no * 1000);
    else if (what === 'title') {
      const { id } = cardsOf('Alpha')[0] ?? { id: '' };
      const { answer } = holdNext(vi.spyOn(backend, 'patchCard'));
      void board.setCardTitle(id, 'New');
      titled = async () => {
        answer(await patch(board.boardId, id, { title: 'New' }));
      };
    } else if (what === 'titled') await titled?.();
    else if (what === 'theirs') {
      const updatedProperties = { [STATUS]: 'done' };
      await other.patchCard(board.boardId, cardsOf('Alpha')[0]?.id ?? '', { updatedProperties });
    } else if (what === 'news') news.answer(undefined);
    else if (what === 'undo') {
      undoing.push(held<undefined>());
      void workspace.undoLast();
    } else if (what === 'undone') undoing.at(-1)?.answer(undefined);
    else if (what === 'redo') void workspace.redoLast();
    else if (what.endsWith('!')) turn(no).refuse();
    else if (what.endsWith('.')) await turn(no).serve();
    else await turn(no).tell();
    await setImmediate();
  }
}

it.each([
  ['', ''],
  [', after one refused as it was done again', 'Alpha doing, 0, undo, undone, redo, 1!'],
])('goes over the answers of the last seconds alone, and undoes them all%s', async (_, before) => {
  const scene = await opened();
  const { columns, drop, turn, turns, undone } = scene;
  const start = columns();
  if (before) await play(scene, before);
  const first = turns.length;
  /** How often the versions of each answer were read since. */
  const reads: number[] = [];
  for (let no = 0; no < 20; no += 1) {
    vi.advanceTimersByTime(1000);
    reads.fill(0);
    const dropped = drop('Alpha', no % 2 === 0 ? 'doing' : 'done');
    const { cards } = await turn(first + no).serve();
    reads.push(0);
    for (const card of cards) {
      const { updatedAt } = card;
      const read = () => ((reads[no] = (reads[no] ?? 0) + 1), updatedAt);
      Object.defineProperty(card, 'updatedAt', { get: read, enumerable: true });
    }
    await turn(first + no).tell();
    await dropped;
  }
  expect(reads.at(-2)).toBeGreaterThan(0);
  expect(reads.slice(0, -4)).toEqual(Array.from({ length: 16 }, () => 0));
  expect(await undone()).toEqual([start, start, start]);
});

it.each([
  ['tells an earlier one answered late', 'Alpha doing, Alpha done, 1., 0., 1, +3, 0, Beta done, 2'],
  ['is told by a later one done first', 'Alpha doing, Alpha done, 1., 0., 0, +3, Beta done, 2, 1'],
  [
    'was made after one that waits to be sent, with others that come',
    'title, New+Beta done, waits, Beta doing, 0, +1, Gamma todo, 1, +2, Gamma done, 2, titled, 3',
  ],
  [
    'was made after one that waits to be sent, with none that comes',
    'title, New+Beta done, waits, Beta doing, 0, +3, titled, 1',
  ],
  ['overtook an undo, with none that comes', 'Alpha doing, 0, undo, Alpha done, 1, +3, undone'],
  [
    'overtook an undo, with others that come',
    'Alpha doing, 0, undo, Alpha done, 1, +1, Beta done, 2, +2, Beta doing, 3, undone',
  ],
  [
    'overtook an undo of one forgotten by then',
    'Alpha doing, 0, +3, undo, Alpha done, 1, +3, undone',
  ],
  [
    'may be told of a change made before it',
    'Alpha doing, theirs, 0, Beta done, 1, +1, news',
    'done',
  ],
])('stays as long as it %s', async (_, steps, left = 'todo') => {
  const scene = await opened(steps.startsWith('title') ? advancing : undefined);
  const [, ...others] = scene.columns();
  const all = [['Alpha', left], ...others];
  await play(scene, steps);
  expect(await scene.undone()).toEqual([all, all, all]);
  expect(scene.report).not.toHaveBeenCalled();
});

it('keeps what the first cards of an undo were answered with, though the rest is refused', async () => {
  // All at one place: a card put among them has them numbered anew, more than one request takes.
  const cards = Array.from({ length: 220 }, (_, no) => {
    const properties = { [STATUS]: no === 219 ? 'doing' : 'todo' };
    const fields = { icon: '', isTemplate: false, order: 'V', properties };
    return { id: `n${no}`, title: `Card${no}`, fields, body: null };
  });
  const scene = await opened(undefined, { ...SMALL, cards });
  const { backend, cardsOf, drop, turn, workspace } = scene;
  const revert = backend.revertCards.bind(backend);
  const first = held<undefined>();
  const asked = vi.spyOn(backend, 'revertCards');
  asked.mockImplementationOnce(async (...items) => {
    const reverted = await revert(...items);
    await first.promise;
    return reverted;
  });
  asked.mockRejectedValueOnce(new Error('refused'));
  void drop('Card219', 'todo', '1');
  await turn(0).tell();
  await setImmediate();
  const undoing = workspace.undoLast();
  await setImmediate();
  void drop('Card219', 'done');
  await turn(1).tell();
  first.answer(undefined);
  await undoing;
  expect(asked.mock.calls.map(([, items]) => items.length)).toEqual([200, expect.any(Number)]);
  await workspace.undoLast();
  const [{ id } = { id: '' }] = cardsOf('Card219');
  expect(asked.mock.lastCall?.[1]).toEqual([
    { cardId: id, updatedProperties: { [STATUS]: 'doing' } },
  ]);
});
