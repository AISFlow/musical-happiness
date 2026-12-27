/** The computed values of an open board: read when held, again after changes, dropped when let go. */
import { SvelteMap } from 'svelte/reactivity';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  computedNumber,
  computedOf,
  displayComputed,
  exportComputed,
  type ComputedCards,
} from '$lib/logic/computed.svelte.ts';
import type { Container } from '$lib/logic/wire.ts';
import type { Change } from '$lib/state/changes.ts';
import type { Computed } from '$lib/state/computed-types.ts';
import { COMPUTED_REREAD_MS, ComputedValues } from '$lib/state/computed-values.svelte.ts';
import { timeTracker } from '$lib/state/time.svelte.ts';
import type { TimeEntry, TimeTracking } from '$lib/state/time-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** A workspace whose backend answers `values` with what the test hands it, one reading at a time. */
function fakeWorkspace() {
  const answers: ((cards: ComputedCards) => void)[] = [];
  const refusals: ((error: unknown) => void)[] = [];
  const listeners = new Set<{ id: string; listener: (change: Change) => void }>();
  /** The boards listed, by identifier, whose change is followed as the workspace's is. */
  const boards = new SvelteMap<string, Container>();
  const values = vi.fn(
    () =>
      new Promise<ComputedCards>((resolve, reject) => {
        answers.push(resolve);
        refusals.push(reject);
      }),
  );
  const ends = vi.fn((_error: unknown, _reading?: boolean) => false);
  const computed: Computed = { values, preview: vi.fn() };
  const workspace = {
    info: { id: 'ws' },
    ends,
    get containers() {
      return [...boards.values()];
    },
    backend: {
      computed: () => Promise.resolve(computed),
      watchContainer: (id: string, listener: (change: Change) => void) => {
        const watching = { id, listener };
        listeners.add(watching);
        return () => listeners.delete(watching);
      },
    },
  } as unknown as Workspace;
  /** Tells of a change of the board `of`, or of every one. */
  const tell = (kind: Change['kind'], of?: string) => {
    for (const { id, listener } of listeners) {
      if (of === undefined || id === of) listener({ kind } as Change);
    }
  };
  return { workspace, values, answers, refusals, ends, listeners, boards, tell };
}

const flush = async () => {
  for (let i = 0; i < 5; i += 1) await Promise.resolve();
};

const ESTIMATE = { c1: { double: { type: 'number', value: 6 } } } satisfies ComputedCards;

describe('the computed values of a board', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('are read when held, once again after a burst of changes, and forgotten when let go', async () => {
    const { workspace, values, answers, listeners, tell } = fakeWorkspace();
    const board = new ComputedValues(workspace, 'b1');
    const release = board.retain();
    await flush();
    expect(values).toHaveBeenCalledOnce();
    answers[0]?.(ESTIMATE);
    await flush();
    expect(computedNumber('c1', 'double')).toBe(6);

    tell('blocks');
    tell('container');
    tell('members');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS - 1);
    expect(values).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(values).toHaveBeenCalledTimes(2);
    answers[1]?.({ c1: { double: { type: 'error', value: 'divisionByZero' } } });
    await flush();
    expect(computedOf('c1', 'double')).toEqual({ type: 'error', value: 'divisionByZero' });

    release();
    release();
    expect(computedOf('c1', 'double')).toBeUndefined();
    expect(listeners.size).toBe(0);
  });

  it('drop a reading a later one overtook', async () => {
    const { workspace, answers, tell } = fakeWorkspace();
    const board = new ComputedValues(workspace, 'b2');
    const release = board.retain();
    await flush();
    tell('resync');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    answers[1]?.({ c2: { sum: { type: 'number', value: 2 } } });
    await flush();
    answers[0]?.({ c2: { sum: { type: 'number', value: 1 } } });
    await flush();
    expect(computedNumber('c2', 'sum')).toBe(2);
    release();
  });

  it('stop while the board is parked, and read again for their holders when it is back', async () => {
    const { workspace, values, answers, listeners } = fakeWorkspace();
    const board = new ComputedValues(workspace, 'b3');
    const release = board.retain();
    await flush();
    answers[0]?.({ c3: { n: { type: 'number', value: 3 } } });
    await flush();

    board.pause();
    expect(computedOf('c3', 'n')).toBeUndefined();
    expect(listeners.size).toBe(0);
    board.reread();
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    expect(values).toHaveBeenCalledOnce();

    board.resume();
    await flush();
    expect(values).toHaveBeenCalledTimes(2);
    answers[1]?.({ c3: { n: { type: 'number', value: 4 } } });
    await flush();
    expect(computedNumber('c3', 'n')).toBe(4);
    release();
    board.resume();
    await flush();
    expect(values).toHaveBeenCalledTimes(2);
  });

  it('are read again as the boards change that their rollups gather of, and those are let go with them', async () => {
    const { workspace, values, listeners, boards, tell } = fakeWorkspace();
    const listed = (id: string, ...linked: string[]) => {
      const cardProperties = linked.flatMap((to) => [
        { id: `to ${to}`, type: 'relation', pairedBoardId: to },
        { id: to, type: 'rollup', rollup: { source: 'relation', relationPropertyId: `to ${to}` } },
      ]);
      boards.set(id, { id, cardProperties } as unknown as Container);
    };
    const watched = () => [...listeners].map(({ id }) => id);
    let readings = 1;
    const settled = async (rereads: number, why: string) => {
      await flush();
      await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
      expect(values, why).toHaveBeenCalledTimes((readings += rereads));
    };
    listed('own', 'own', 'x');
    listed('x');
    const release = new ComputedValues(workspace, 'own').retain();
    expect(watched()).toEqual(['own', 'x']);
    await settled(0, 'one reading of the board as it was opened');
    for (const kind of ['blocks', 'container', 'containerDeleted', 'members'] as const) {
      tell(kind, 'x');
      await settled(1, kind);
    }
    boards.delete('x');
    await settled(1, 'a board no longer listed');
    listed('x');
    await settled(1, 'a board listed again');
    listed('own', 'y');
    await settled(1, 'another relation');
    expect(watched()).toEqual(['own', 'y']);
    release();
    expect(listeners.size).toBe(0);
    listed('own', 'x');
    await settled(0, 'nothing holds the values');
    expect(listeners.size).toBe(0);
  });

  it('stay as they were when a reading is refused, which goes to the session', async () => {
    const { workspace, answers, refusals, ends, tell } = fakeWorkspace();
    const board = new ComputedValues(workspace, 'b5');
    const release = board.retain();
    await flush();
    answers[0]?.({ c5: { n: { type: 'number', value: 7 } } });
    await flush();
    tell('blocks');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    const refused = new Error('offline');
    refusals[1]?.(refused);
    await flush();
    expect(ends).toHaveBeenCalledWith(refused, true);
    expect(computedNumber('c5', 'n')).toBe(7);
    release();
  });

  it('keep nothing of a card no longer in the answer', async () => {
    const { workspace, answers, tell } = fakeWorkspace();
    const board = new ComputedValues(workspace, 'b4');
    const release = board.retain();
    await flush();
    answers[0]?.({
      gone: { n: { type: 'number', value: 1 } },
      kept: { n: { type: 'number', value: 2 } },
    });
    await flush();
    tell('blocksDeleted');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    answers[1]?.({ kept: { n: { type: 'number', value: 2 } } });
    await flush();
    expect(computedOf('gone', 'n')).toBeUndefined();
    expect(computedNumber('kept', 'n')).toBe(2);
    release();
  });

  it('rereads when time entries change on the workspace time tracker', async () => {
    const entry: TimeEntry = {
      id: 'te1',
      workspaceId: 'ws',
      containerId: 'b6',
      blockId: 'c6',
      targetKind: 'card',
      targetTitle: 'Card 6',
      kind: 'work',
      note: '',
      startedAt: 1000,
      endedAt: 4600_000,
      createdAt: 1000,
      updatedAt: 4600_000,
    };
    const time: TimeTracking = {
      getActiveTimeEntry: vi.fn(() => Promise.resolve(null)),
      startTimeEntry: vi.fn(() => Promise.resolve({ entry: { ...entry, endedAt: null } })),
      stopTimeEntry: vi.fn(() => Promise.resolve(entry)),
      listTimeEntries: vi.fn(() =>
        Promise.resolve({
          entries: [],
          summary: { totalMs: 0, byKind: { lecture: 0, study: 0, work: 0, other: 0 }, count: 0 },
        }),
      ),
      createTimeEntry: vi.fn(() => Promise.resolve(entry)),
      patchTimeEntry: vi.fn(() => Promise.resolve(entry)),
      deleteTimeEntry: vi.fn(() => Promise.resolve()),
    };
    const { workspace, values, answers } = fakeWorkspace();
    (workspace.backend as unknown as { time: TimeTracking }).time = time;
    const tracker = timeTracker(workspace);
    if (!tracker) throw new Error('expected time tracker');
    const stopTracker = tracker.start();

    const board = new ComputedValues(workspace, 'b6');
    const release = board.retain();
    await flush();
    expect(values).toHaveBeenCalledTimes(1);
    answers[0]?.({ c6: { logged: { type: 'number', value: 0 } } });
    await flush();

    await tracker.stopTimer();
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    expect(values).toHaveBeenCalledTimes(2);
    answers[1]?.({ c6: { logged: { type: 'number', value: 1 } } });
    await flush();
    expect(computedNumber('c6', 'logged')).toBe(1);

    await tracker.createEntry({
      kind: 'work',
      startedAt: 1000,
      endedAt: 4600_000,
      blockId: 'c6',
      containerId: 'b6',
    });
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    expect(values).toHaveBeenCalledTimes(3);

    await tracker.patchEntry('te1', { note: 'updated' });
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    expect(values).toHaveBeenCalledTimes(4);

    await tracker.deleteEntry('te1');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    expect(values).toHaveBeenCalledTimes(5);

    release();
    await tracker.deleteEntry('te1');
    await vi.advanceTimersByTimeAsync(COMPUTED_REREAD_MS);
    await flush();
    expect(values).toHaveBeenCalledTimes(5);
    stopTracker();
  });
});

describe('a computed value as text', () => {
  const context = { locale: 'en-US', timeZone: 'UTC', now: Date.UTC(2026, 11, 8) };

  it('is written as the reader writes it, a fault as a spreadsheet writes one', () => {
    expect(displayComputed({ type: 'number', value: 1234.5 }, context)).toBe('1,234.5');
    expect(displayComputed({ type: 'bool', value: true }, context)).toBe('✓');
    expect(displayComputed({ type: 'text', value: 'late' }, context)).toBe('late');
    expect(displayComputed({ type: 'date', value: { from: '2026-12-31' } }, context)).toBe(
      'December 31',
    );
    expect(displayComputed({ type: 'error', value: 'divisionByZero' }, context)).toBe('#DIV/0!');
    expect(displayComputed(undefined, context)).toBe('');
  });

  it('shows a moment on the reader’s clock, where a formula’s text holds it in UTC', () => {
    // 2026-03-05 16:00 UTC is 2026-03-06 01:00 in Seoul.
    const moment = { type: 'date', value: { from: Date.UTC(2026, 2, 5, 16) } } as const;
    expect(displayComputed(moment, context)).toMatch(/March 05.*4:00/);
    expect(displayComputed(moment, { ...context, timeZone: 'Asia/Seoul' })).toMatch(
      /March 06.*1:00/,
    );
  });

  it('goes into a CSV file as the server writes it: numbers, ISO dates, booleans, and blank faults', () => {
    expect(exportComputed({ type: 'number', value: 1234.5 })).toBe(1234.5);
    expect(exportComputed({ type: 'text', value: 'late' })).toBe('late');
    expect(exportComputed({ type: 'bool', value: true })).toBe('true');
    expect(exportComputed({ type: 'bool', value: false })).toBe('false');
    expect(exportComputed({ type: 'date', value: { from: '2026-12-31' } })).toBe('2026-12-31');
    expect(
      exportComputed({ type: 'date', value: { from: Date.UTC(2026, 11, 31, 9, 30, 0, 500) } }),
    ).toBe('2026-12-31T09:30:00Z');
    expect(exportComputed({ type: 'error', value: 'notFinite' })).toBe('');
    expect(exportComputed(undefined)).toBe('');
  });
});
