/**
 * A block's writes the server did not read (`BlockWrites`), kept field by field
 * and sent again by themselves: never folded into a later write, never taken
 * back by another's refusal, sent a field a request as quiet as their write was,
 * not while a write of their field begun later is under way, and asked for
 * before the page is left until the server has stored them. And what a refused
 * write leaves of a block that is shown in a newer version than the one held, or
 * that was deleted meanwhile.
 */
import { describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import { BlockWrites } from '$lib/state/board-writes.ts';

import { held, holdNext } from '../support/held.ts';
import { openFirstBoard, settle } from './support.ts';

interface Block {
  id: string;
  updatedAt: number;
  title: string;
  properties: Record<string, unknown>;
}

interface Patch {
  title?: string;
  updatedProperties?: Record<string, unknown>;
  deletedProperties?: string[];
  readAt?: number;
}

function apply(block: Block, patch: Patch): Block {
  const properties = { ...block.properties, ...patch.updatedProperties };
  for (const id of patch.deletedProperties ?? []) Reflect.deleteProperty(properties, id);
  return { ...block, ...(patch.title === undefined ? {} : { title: patch.title }), properties };
}

const BUSY = (): BackendError => new BackendError(429, { reason: 'large_bodies_busy' });
/** What the server did not read (the size is the server's to judge, not the writes'). */
const LONG = 'a long note';

type Send = (id: string, patch: Patch, own: unknown, quiet: boolean) => Promise<Block>;

/** A card's writes, sent by `send`, with what keeps them recorded (`kept.keep`). */
function writes(send: Send) {
  let shown: Block | undefined = { id: 'c', updatedAt: 1, title: 'Card', properties: {} };
  const kept = { keep: vi.fn(), saved: vi.fn() };
  const blocks = new BlockWrites<Block, Patch>('updatedProperties', 'deletedProperties', {
    shown: () => shown,
    apply,
    show: (block) => {
      shown = block;
    },
    answered: (block) => {
      shown = block;
    },
    send: (id, patch, own, quiet) => send(id, patch, own, quiet),
    kept,
  });
  /** What keeps the card's save: how it sends it again, and whether it is still there. */
  const keeper = (): { again: () => Promise<void>; there: () => boolean } => {
    const [, how, there] = kept.keep.mock.calls.at(-1) as [string, unknown, unknown];
    return typeof how === 'function'
      ? { again: how as () => Promise<void>, there: there as () => boolean }
      : (how as { again: () => Promise<void>; there: () => boolean });
  };
  return {
    blocks,
    kept,
    keeper,
    shown: () => {
      if (!shown) throw new Error('the card is gone');
      return shown;
    },
    /** Another version comes on screen past the writes, or the card goes. */
    replace: (change: (block: Block) => Block | undefined) => {
      shown = shown && change(shown);
    },
    isShown: () => shown !== undefined,
  };
}

/** A send that stores what it is given over the block as shown when it was sent. */
function storing(sent: { patch: Patch; quiet: boolean }[], refusals: Error[] = []): Send {
  let version = 1;
  let stored: Block = { id: 'c', updatedAt: 1, title: 'Card', properties: {} };
  return (_id, patch, _own, quiet) => {
    // As the request goes: an empty list of values cleared says nothing.
    const { deletedProperties, ...rest } = structuredClone(patch);
    const named = deletedProperties?.length ? { ...rest, deletedProperties } : rest;
    sent.push({ patch: named, quiet });
    const refusal = refusals.shift();
    if (refusal) return Promise.reject(refusal);
    version += 1;
    stored = { ...apply(stored, patch), updatedAt: version };
    return Promise.resolve(stored);
  };
}

describe('a value kept unsaved', () => {
  it('is not folded into a later write, which goes as it was made, its version guard included', async () => {
    const sent: { patch: Patch; quiet: boolean }[] = [];
    const { blocks } = writes(storing(sent, [BUSY()]));
    await blocks
      .write('c', { updatedProperties: { note: LONG } }, { deletedProperties: ['note'] })
      .catch(() => undefined);
    await blocks.write(
      'c',
      { updatedProperties: { status: 'done' }, readAt: 5 },
      {
        updatedProperties: { status: 'open' },
      },
    );
    expect(sent.at(-1)?.patch).toEqual({ updatedProperties: { status: 'done' }, readAt: 5 });
  });

  it('stays kept and shown when a later write of its card is refused for another reason', async () => {
    const sent: { patch: Patch; quiet: boolean }[] = [];
    const invalid = new BackendError(400, { reason: 'invalid' });
    const { blocks, kept, keeper, shown } = writes(storing(sent, [BUSY(), invalid]));
    await blocks
      .write('c', { updatedProperties: { note: LONG } }, { deletedProperties: ['note'] })
      .catch(() => undefined);
    await blocks.write('c', { title: 'Renamed' }, { title: 'Card' }).catch(() => undefined);
    expect([shown().title, shown().properties.note]).toEqual(['Card', LONG]);
    expect(kept.saved).not.toHaveBeenCalled();
    expect(keeper().there()).toBe(true);
  });

  it('is sent again a field a request, as quiet as its write was', async () => {
    const sent: { patch: Patch; quiet: boolean }[] = [];
    const { blocks, keeper } = writes(storing(sent, [BUSY()]));
    const both = { title: 'Long', updatedProperties: { note: LONG } };
    await blocks
      .write('c', both, { title: 'Card', deletedProperties: ['note'] })
      .catch(() => undefined);
    await keeper().again();
    expect(sent.slice(1)).toEqual([
      { patch: { title: 'Long' }, quiet: false },
      { patch: { updatedProperties: { note: LONG } }, quiet: false },
    ]);
  });

  it('is not sent again while a write of its field begun later is under way, nor once that is stored', async () => {
    const sent: { patch: Patch; quiet: boolean }[] = [];
    const store = storing(sent, [BUSY()]);
    let later = (): void => undefined;
    const send: Send = (id, patch, own, quiet) => {
      if (patch.updatedProperties?.note !== 'short') return store(id, patch, own, quiet);
      // The later write waits in the card's turn until let go.
      return new Promise((resolve) => {
        later = () => {
          resolve(store(id, patch, own, quiet));
        };
      });
    };
    const { blocks, keeper, kept } = writes(send);
    await blocks
      .write('c', { updatedProperties: { note: LONG } }, { deletedProperties: ['note'] })
      .catch(() => undefined);
    const keeping = keeper();
    const writing = blocks.write(
      'c',
      { updatedProperties: { note: 'short' } },
      {
        updatedProperties: { note: LONG },
      },
    );
    await keeping.again();
    later();
    await writing;
    await keeping.again();
    expect(sent.map(({ patch }) => patch.updatedProperties?.note)).toEqual([LONG, 'short']);
    expect(kept.saved).toHaveBeenCalled();
  });

  it('is asked for before the page is left while it is sent again, until it is stored', async () => {
    const sent: { patch: Patch; quiet: boolean }[] = [];
    const store = storing(sent, [BUSY()]);
    let stored = (): void => undefined;
    let first = true;
    const send: Send = (id, patch, own, quiet) => {
      if (first) {
        first = false;
        return store(id, patch, own, quiet);
      }
      return new Promise((resolve) => {
        stored = () => {
          resolve(store(id, patch, own, quiet));
        };
      });
    };
    const { blocks, keeper, kept } = writes(send);
    await blocks
      .write('c', { updatedProperties: { note: LONG } }, { deletedProperties: ['note'] })
      .catch(() => undefined);
    const keeping = keeper();
    const again = keeping.again();
    await Promise.resolve();
    expect([keeping.there(), kept.saved.mock.calls.length]).toEqual([true, 0]);
    stored();
    await again;
    expect(kept.saved).toHaveBeenCalledWith('c');
  });
});

describe('a version older than the one shown, held while a write is under way', () => {
  const change = { title: 'New', updatedProperties: { status: 'done' } };
  const back = { title: 'Card', updatedProperties: { status: 'todo' } };
  /** The card in version 5, a write of its title and status out, and version 3 told late. */
  const scene = (send: Send) => {
    const made = writes(send);
    made.replace((card) => ({ ...card, updatedAt: 5, properties: { status: 'todo', stage: 'b' } }));
    const done = made.blocks.write('c', change, back);
    const late = { id: 'c', updatedAt: 3, title: 'Old', properties: { status: 'doing' } };
    expect(made.blocks.receive(late)).toBe(false);
    return { ...made, done };
  };
  const shownAs = (title: string, status: string, updatedAt = 5, stage = 'b'): Block => {
    return { id: 'c', updatedAt, title, properties: { status, stage } };
  };

  it('does not take the place of it where the write is refused, which alone is taken back', async () => {
    const { done, shown } = scene(() => Promise.reject(new BackendError(403)));
    await expect(done).rejects.toThrow();
    expect(shown()).toEqual(shownAs('Card', 'todo'));
  });

  /** Somebody else's version comes on screen past the writes, with a value the write gave too. */
  const theirs = (card: Block): Block => ({
    ...card,
    updatedAt: 9,
    title: 'Theirs',
    properties: { status: 'done', stage: 'c' },
  });

  it('nor of one that came meanwhile, which stays as it is, also where it has the same value', async () => {
    const write = held<Block>();
    const { done, replace, shown } = scene(() => write.promise);
    replace(theirs);
    write.refuse(new BackendError(403));
    await expect(done).rejects.toThrow();
    expect(shown()).toEqual(shownAs('Theirs', 'done', 9, 'c'));
  });

  it('nor where the write is kept, nor where it is sent again and kept once more', async () => {
    const { blocks, done, keeper, shown } = scene(() => Promise.reject(BUSY()));
    await done;
    expect(shown()).toEqual(shownAs('New', 'done'));
    const again = keeper().again();
    blocks.receive({ id: 'c', updatedAt: 4, title: 'Old', properties: {} });
    await again;
    expect(shown()).toEqual(shownAs('New', 'done'));
  });

  it('nor of what a drop shows over it, where the write is kept', async () => {
    const write = held<Block>();
    const { done, replace, shown } = scene(() => write.promise);
    const dropped = shownAs('New', 'doing');
    replace(() => dropped);
    write.refuse(BUSY());
    await done;
    expect(shown()).toEqual(dropped);
  });

  it('nor of one that came meanwhile, over which what is kept is shown', async () => {
    const sends = [held<Block>(), held<Block>()];
    let sent = 0;
    const { done, keeper, replace, shown } = scene(
      () => sends[sent++]?.promise ?? held<Block>().promise,
    );
    replace(theirs);
    sends[0]?.refuse(BUSY());
    await done;
    expect(shown()).toEqual(shownAs('New', 'done', 9, 'c'));
    const again = keeper().again();
    replace((card) => ({ ...theirs(card), updatedAt: 10 }));
    sends[1]?.refuse(BUSY());
    await again;
    expect(shown()).toEqual(shownAs('New', 'done', 10, 'c'));
  });

  it('is shown where it is as new, or the answer of another write is', async () => {
    const same = scene(() => Promise.reject(new BackendError(403)));
    same.blocks.receive(shownAs('Told', 'doing'));
    await expect(same.done).rejects.toThrow();
    expect(same.shown()).toEqual(shownAs('Told', 'doing'));
    const sends = new Map([
      ['title', held<Block>()],
      ['updatedProperties', held<Block>()],
    ]);
    const { blocks, shown } = writes((_id, patch) => {
      return sends.get(Object.keys(patch)[0] ?? '')?.promise ?? held<Block>().promise;
    });
    const title = blocks.write('c', { title: 'New' }, { title: 'Card' });
    const status = { updatedProperties: { status: 'done' } };
    const refused = blocks.write('c', status, { deletedProperties: ['status'] });
    sends.get('title')?.answer({ id: 'c', updatedAt: 2, title: 'New', properties: {} });
    await title;
    expect(shown()).toMatchObject({ title: 'New', properties: { status: 'done' } });
    sends.get('updatedProperties')?.refuse(new BackendError(403));
    await expect(refused).rejects.toThrow();
    expect(shown()).toEqual({ id: 'c', updatedAt: 2, title: 'New', properties: {} });
  });
});

describe('a block that goes while a write of it is under way', () => {
  const back = { id: 'c', updatedAt: 7, title: 'Back', properties: {} };
  /** A write of its title out, a version held, and then `steps`, `gone` and `back` in their turn. */
  const scene = (steps: string) => {
    const write = held<Block>();
    const made = writes(() => write.promise);
    const done = made.blocks.write('c', { title: 'New' }, { title: 'Card' }).catch(() => undefined);
    made.blocks.receive({ ...back, updatedAt: 6, title: 'Held' });
    for (const step of steps.split(', ')) {
      if (step === 'back') made.blocks.receive(back);
      else made.replace(() => undefined);
      if (step === 'gone') made.blocks.deleted(['c']);
    }
    return { ...made, done, write };
  };

  // `off` is off the board with no word of it: the reader's own deletion, a reading without it.
  it.each([
    ['is not brought back by what was held before', 'gone', false],
    ['nor where nothing was told of it yet', 'off', false],
    ['is shown as it came back since', 'gone, back', true],
    ['is not where it went again', 'gone, back, gone', false],
  ])('%s, refused or stored', async (_, steps, isThere) => {
    const refused = scene(steps);
    refused.write.refuse(new BackendError(404));
    await refused.done;
    expect(refused.isShown()).toBe(isThere);
    if (isThere) expect(refused.shown()).toEqual(back);
    const stored = scene(steps);
    // The server did the write before it was deleted.
    stored.write.answer({ ...back, updatedAt: 5, title: 'New' });
    await stored.done;
    expect(stored.isShown()).toBe(isThere);
    if (isThere) expect(stored.shown()).toEqual(back);
  });

  it('is not shown for what came back during an earlier write', async () => {
    const { blocks, done, isShown, replace, write } = scene('gone, back');
    write.refuse(new BackendError(404));
    await done;
    const again = blocks.write('c', { title: 'New' }, { title: 'Back' }).catch(() => undefined);
    blocks.receive({ ...back, updatedAt: 8 });
    replace(() => undefined);
    await again;
    expect(isShown()).toBe(false);
  });

  it.each([
    ['cards', 'patchCard'],
    ['views', 'patchView'],
  ] as const)('is told of by the board, of its %s', async (what, patch) => {
    const { backend, board, other } = await openFirstBoard();
    const [{ id } = { id: '' }] = board[what];
    const has = () => board[what].some((one) => one.id === id);
    const isCard = what === 'cards';
    const does = {
      delete: () =>
        isCard ? other.batchDeleteCards(board.boardId, [id]) : other.deleteView(board.boardId, id),
      restore: () =>
        isCard
          ? other.batchRestoreCards(board.boardId, [id])
          : other.restoreView(board.boardId, id),
    };
    for (const [isThere, steps] of [
      [true, ['delete', 'restore']],
      [false, ['delete', 'restore', 'delete']],
    ] as const) {
      const write = holdNext(vi.spyOn(backend, patch) as Parameters<typeof holdNext>[0]);
      const written = isCard
        ? board.setCardTitle(id, 'New')
        : board.changeView(id, (view) => ({ ...view, title: 'New' }));
      for (const step of steps) {
        await does[step]();
        await settle();
        expect(has()).toBe(false);
      }
      write.refuse(new BackendError(404));
      await written;
      expect(has()).toBe(isThere);
    }
  });
});
