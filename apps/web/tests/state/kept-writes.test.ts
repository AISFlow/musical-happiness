/**
 * A block's writes the server did not read (`BlockWrites`), kept field by field
 * and sent again by themselves: never folded into a later write, never taken
 * back by another's refusal, sent a field a request as quiet as their write was,
 * not while a write of their field begun later is under way, and asked for
 * before the page is left until the server has stored them. And what a refused
 * write leaves of a block that is shown in a newer version than the one held.
 */
import { describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import { BlockWrites } from '$lib/state/board-writes.ts';

import { held } from '../support/held.ts';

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

  it('nor of one that came meanwhile, whose own values stay', async () => {
    const write = held<Block>();
    const { done, replace, shown } = scene(() => write.promise);
    replace((card) => ({
      ...card,
      updatedAt: 9,
      title: 'Theirs',
      properties: { status: 'done', stage: 'c' },
    }));
    write.refuse(new BackendError(403));
    await expect(done).rejects.toThrow();
    expect(shown()).toEqual(shownAs('Theirs', 'todo', 9, 'c'));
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

  it('is shown where it is as new, and brings no card back that is gone', async () => {
    const same = scene(() => Promise.reject(new BackendError(403)));
    same.blocks.receive(shownAs('Told', 'doing'));
    await expect(same.done).rejects.toThrow();
    expect(same.shown()).toEqual(shownAs('Told', 'doing'));
    const gone = scene(() => Promise.reject(new BackendError(404)));
    gone.replace(() => undefined);
    await expect(gone.done).rejects.toThrow();
    expect(gone.isShown()).toBe(false);
  });
});
