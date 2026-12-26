/**
 * Auto-shift when a write is refused, overtaken or undone (features/views/gantt/
 * date-change.svelte.ts): a drag that fails puts back what it moved, and leaves
 * alone what a later drag or somebody else has written since.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { CalendarDate } from '$lib/logic/dates.ts';
import { relationLink, type Card, type PropertyValue } from '$lib/logic/wire.ts';

import {
  buildUndoBoard,
  createDateChange,
  datedCard,
  destroyDateChanges,
  DUE,
  type UndoBoardOptions,
} from './autoshift-host.ts';

afterEach(destroyDateChanges);

describe('Gantt Auto-shift rollback and concurrent edits', () => {
  it('prevents partial-failure drift when root or a successor write fails, with clean Undo/Redo', async () => {
    // Case 1: root fails -> successors are never even written, undo stack stays empty
    const a1 = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b1 = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
      relationLink('a', 'fs', 0),
    ]);
    const rootFail = buildUndoBoard([a1, b1], {
      shouldFail: (id) => id === 'a',
    });
    const dc1 = createDateChange(rootFail.board);
    dc1.setAutoShift(true);
    dc1.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(dc1.writing).toBe(0);
    });
    expect(rootFail.writes.map((w) => w.cardId)).toEqual(['a']);
    expect(rootFail.dueOf('a')).toEqual({
      from: '2026-11-10',
      to: '2026-11-12',
    });
    expect(rootFail.dueOf('b')).toEqual({
      from: '2026-11-13',
      to: '2026-11-14',
    });
    expect(dc1.status).toBe('');
    expect(rootFail.undo.canUndo).toBe(false);

    // Case 2: root and `b` succeed, `c` fails -> `a` and `b` roll back cleanly; undo/redo stay consistent
    const a2 = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b2 = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
      relationLink('a', 'fs', 0),
    ]);
    const c2 = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
      relationLink('b', 'fs', 0),
    ]);
    const partial = buildUndoBoard([a2, b2, c2], {
      shouldFail: (id, value) => id === 'c' && value !== undefined,
    });
    const dc2 = createDateChange(partial.board);
    dc2.setAutoShift(true);
    dc2.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(dc2.writing).toBe(0);
    });
    expect(partial.dueOf('a')).toEqual({
      from: '2026-11-10',
      to: '2026-11-12',
    });
    expect(partial.dueOf('b')).toEqual({
      from: '2026-11-13',
      to: '2026-11-14',
    });
    expect(partial.dueOf('c')).toEqual({
      from: '2026-11-14',
      to: '2026-11-15',
    });
    expect(dc2.status).toBe('');
    expect(partial.undo.canUndo).toBe(false);
    expect(partial.undo.canRedo).toBe(false);

    // Undo and Redo must NEVER resurrect a half-shifted state
    await partial.undo.undo();
    expect(partial.dueOf('a')).toEqual({
      from: '2026-11-10',
      to: '2026-11-12',
    });
    expect(partial.dueOf('b')).toEqual({
      from: '2026-11-13',
      to: '2026-11-14',
    });
    await partial.undo.redo();
    expect(partial.dueOf('a')).toEqual({
      from: '2026-11-10',
      to: '2026-11-12',
    });
    expect(partial.dueOf('b')).toEqual({
      from: '2026-11-13',
      to: '2026-11-14',
    });
  });

  it('invalidates stale rollback on concurrent drag or remote WebSocket update and leaves no aborted UndoManager step', async () => {
    function deferredGate() {
      let resolve!: () => void;
      const promise = new Promise<void>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    }

    // 1. Prior user edit + remote WebSocket update arriving on `b` before `c` fails:
    //    `a` rolls back, remote WS value on `b` stays intact, and prior undo entry stays on top.
    const priorCard = datedCard('p', { from: '2026-11-01' });
    const a1 = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b1 = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
      relationLink('a', 'fs', 0),
    ]);
    const c1 = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
      relationLink('b', 'fs', 0),
    ]);
    const c1Gate = deferredGate();
    const c1Started = deferredGate();
    const wsBoard = buildUndoBoard([priorCard, a1, b1, c1], {
      beforeWrite: (id) => {
        if (id === 'c') {
          c1Started.resolve();
          return c1Gate.promise;
        }
        return undefined;
      },
      shouldFail: (id, value) => id === 'c' && value !== undefined,
    });
    const wsDc = createDateChange(wsBoard.board);

    // Record a real user edit before the aborted auto-shift gesture.
    wsDc.drop('p', 'move', {
      first: '2026-11-03' as CalendarDate,
      last: '2026-11-03' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(wsDc.writing).toBe(0);
    });
    expect(wsBoard.dueOf('p')).toEqual({ from: '2026-11-03' });
    expect(wsBoard.undo.canUndo).toBe(true);

    wsDc.setAutoShift(true);
    wsDc.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await c1Started.promise;

    // Simulate a remote WebSocket update arriving for `b` while `c` is still in flight.
    wsBoard.store.cards = wsBoard.store.cards.map((card) =>
      card.id === 'b'
        ? {
            ...card,
            updatedAt: card.updatedAt + 50,
            fields: {
              ...card.fields,
              properties: { ...card.fields.properties, [DUE.id]: { from: '2026-11-28' } },
            },
          }
        : card,
    );
    c1Gate.resolve();
    await vi.waitFor(() => {
      expect(wsDc.writing).toBe(0);
    });

    // `a` rolled back to Nov 10..12, `b` preserved remote WS Nov 28, and a single undo reverts `p`!
    expect(wsBoard.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
    expect(wsBoard.dueOf('b')).toEqual({ from: '2026-11-28' });
    expect(wsBoard.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
    await wsBoard.undo.undo();
    expect(wsBoard.dueOf('p')).toEqual({ from: '2026-11-01' });
    expect(wsBoard.dueOf('b')).toEqual({ from: '2026-11-28' });
    expect(wsBoard.undo.canUndo).toBe(false);

    // 2. Concurrent second drag arriving before Drag 1's failing `c` settles:
    //    Drag 1's rollback must NOT overwrite Drag 2's state or status.
    const a2 = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b2 = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
      relationLink('a', 'fs', 0),
    ]);
    const c2 = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
      relationLink('b', 'fs', 0),
    ]);
    const drag1CGate = deferredGate();
    const drag1CStarted = deferredGate();
    let cCalls = 0;
    const raceBoard = buildUndoBoard([a2, b2, c2], {
      beforeWrite: (id) => {
        if (id === 'c') {
          cCalls += 1;
          if (cCalls === 1) {
            drag1CStarted.resolve();
            return drag1CGate.promise;
          }
        }
        return undefined;
      },
      shouldFail: (id, value) =>
        id === 'c' && typeof value === 'object' && 'from' in value && value.from === '2026-11-18',
    });
    const raceDc = createDateChange(raceBoard.board);
    raceDc.setAutoShift(true);

    // Drag 1: move `a` to Nov 15..17 (`c` will stall and fail)
    raceDc.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await drag1CStarted.promise;

    // Drag 2: user immediately drags `a` further to Nov 22..24 (succeeds!)
    raceDc.drop('a', 'move', {
      first: '2026-11-22' as CalendarDate,
      last: '2026-11-24' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(raceBoard.dueOf('c')).toEqual({ from: '2026-11-25', to: '2026-11-26' });
    });

    // Now Drag 1's `c` fails late: must NOT roll back `a`, `b`, `c` or clear Drag 2's status!
    drag1CGate.resolve();
    await vi.waitFor(() => {
      expect(raceDc.writing).toBe(0);
    });
    expect(raceBoard.dueOf('a')).toEqual({ from: '2026-11-22', to: '2026-11-24' });
    expect(raceBoard.dueOf('b')).toEqual({ from: '2026-11-24', to: '2026-11-25' });
    expect(raceBoard.dueOf('c')).toEqual({ from: '2026-11-25', to: '2026-11-26' });
    expect(raceDc.status).toBe('Auto-shifted 2 dependent cards.');

    // (b) 2x `undo.undo()` walks back through Drag 2 AND Drag 1's preserved steps to initial Nov 10..15!
    await raceBoard.undo.undo();
    expect(raceBoard.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
    expect(raceBoard.dueOf('b')).toEqual({ from: '2026-11-17', to: '2026-11-18' });
    expect(raceBoard.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
    expect(raceBoard.undo.canUndo).toBe(true);
    await raceBoard.undo.undo();
    expect(raceBoard.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
    expect(raceBoard.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
    expect(raceBoard.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
    expect(raceBoard.undo.canUndo).toBe(false);
  });

  it('handles unrelated drags, root-superseded overlaps, partial revert failures, and concurrent WS prior/noop updates', async () => {
    function deferredGate() {
      let resolve!: () => void;
      const promise = new Promise<void>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    }

    // (a) Unrelated card `x` drag during failing `a -> b -> c` cascade still rolls back `a` & `b` and preserves `x`'s undo.
    {
      const x = datedCard('x', { from: '2026-11-01' });
      const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const b = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
        relationLink('a', 'fs', 0),
      ]);
      const c = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
        relationLink('b', 'fs', 0),
      ]);
      const cGate = deferredGate();
      const cStarted = deferredGate();
      const boardA = buildUndoBoard([x, a, b, c], {
        beforeWrite: (id) => {
          if (id === 'c') {
            cStarted.resolve();
            return cGate.promise;
          }
          return undefined;
        },
        shouldFail: (id) => id === 'c',
      });
      const dc = createDateChange(boardA.board);
      dc.setAutoShift(true);

      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await cStarted.promise;

      // Drag unrelated card `x` while `c` is still in flight (increments `#changeGen`, leaves `#cardGen` of `a`,`b`,`c` untouched)
      dc.drop('x', 'move', {
        first: '2026-11-05' as CalendarDate,
        last: '2026-11-05' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(boardA.dueOf('x')).toEqual({ from: '2026-11-05' });
      });

      cGate.resolve();
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      expect(boardA.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(boardA.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(boardA.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(boardA.dueOf('x')).toEqual({ from: '2026-11-05' });
      expect(boardA.undo.canUndo).toBe(true);
      await boardA.undo.undo();
      expect(boardA.dueOf('x')).toEqual({ from: '2026-11-01' });
      expect(boardA.undo.canUndo).toBe(false);
    }

    // (b2) Overlapping Drag 2 superseding Drag 1 while `rootCard` (`a`) is in flight preserves Drag 1's root step for 2x undo.
    {
      const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const b = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
        relationLink('a', 'fs', 0),
      ]);
      const c = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
        relationLink('b', 'fs', 0),
      ]);
      const a1Gate = deferredGate();
      const a1Started = deferredGate();
      let aCalls = 0;
      const boardB = buildUndoBoard([a, b, c], {
        beforeWrite: (id) => {
          if (id === 'a') {
            aCalls += 1;
            if (aCalls === 1) {
              a1Started.resolve();
              return a1Gate.promise;
            }
          }
          return undefined;
        },
      });
      const dc = createDateChange(boardB.board);
      dc.setAutoShift(true);

      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await a1Started.promise;
      // Release `a` of Drag 1 right after Drag 2 starts and supersedes `a`!
      a1Gate.resolve();
      dc.drop('a', 'move', {
        first: '2026-11-22' as CalendarDate,
        last: '2026-11-24' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      expect(boardB.dueOf('a')).toEqual({ from: '2026-11-22', to: '2026-11-24' });
      await boardB.undo.undo();
      await boardB.undo.undo();
      expect(boardB.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(boardB.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(boardB.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
    }

    // (c) Compensating revert write failure on `a` while `b`'s revert succeeds strips `b`'s step and keeps `a`'s step undoable.
    {
      const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const b = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
        relationLink('a', 'fs', 0),
      ]);
      const c = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
        relationLink('b', 'fs', 0),
      ]);
      const boardC = buildUndoBoard([a, b, c], {
        shouldFail: (id, value) =>
          id === 'c' ||
          (id === 'a' &&
            typeof value === 'object' &&
            'from' in value &&
            value.from === '2026-11-10'),
      });
      const dc = createDateChange(boardC.board);
      dc.setAutoShift(true);

      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      // `b` reverted to Nov 13..14, `a`'s revert failed so `a` is still Nov 15..17 AND stays undoable!
      expect(boardC.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(boardC.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(boardC.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(boardC.undo.canUndo).toBe(true);

      await boardC.undo.undo();
      expect(boardC.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(boardC.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(boardC.undo.canUndo).toBe(false);
    }

    // (d) Concurrent remote WS no-op (already at target) is skipped from rollback, and concurrent remote WS update to a different date while root is in flight becomes `b`'s rollback `prior`.
    {
      const aNoop = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const bNoop = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
        relationLink('a', 'fs', 0),
      ]);
      const cNoop = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
        relationLink('b', 'fs', 0),
      ]);
      const noopBoard = buildUndoBoard([aNoop, bNoop, cNoop], {
        beforeWrite: (id) => {
          if (id === 'a') {
            // While root `a` is in flight, remote WS moves `b` directly to target Nov 17..18!
            noopBoard.store.cards = noopBoard.store.cards.map((card) =>
              card.id === 'b'
                ? {
                    ...card,
                    updatedAt: card.updatedAt + 10,
                    fields: {
                      ...card.fields,
                      properties: {
                        ...card.fields.properties,
                        [DUE.id]: { from: '2026-11-17', to: '2026-11-18' },
                      },
                    },
                  }
                : card,
            );
          }
          return undefined;
        },
        shouldFail: (id) => id === 'c',
      });
      const noopDc = createDateChange(noopBoard.board);
      noopDc.setAutoShift(true);
      noopDc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(noopDc.writing).toBe(0);
      });
      expect(noopBoard.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      // `b` was already at target via remote WS -> skipped as no-op and NOT reverted!
      expect(noopBoard.dueOf('b')).toEqual({ from: '2026-11-17', to: '2026-11-18' });
      expect(noopBoard.undo.canUndo).toBe(false);

      // Second sub-case of (d): remote WS moves `b` to a DIFFERENT date (Nov 14..15) while `a` is in flight -> becomes `b`'s fresh rollback `prior`!
      const aPrior = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const bPrior = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
        relationLink('a', 'fs', 0),
      ]);
      const cPrior = datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [
        relationLink('b', 'fs', 0),
      ]);
      const priorBoard = buildUndoBoard([aPrior, bPrior, cPrior], {
        beforeWrite: (id) => {
          if (id === 'a') {
            priorBoard.store.cards = priorBoard.store.cards.map((card) =>
              card.id === 'b'
                ? {
                    ...card,
                    updatedAt: card.updatedAt + 10,
                    fields: {
                      ...card.fields,
                      properties: {
                        ...card.fields.properties,
                        [DUE.id]: { from: '2026-11-14', to: '2026-11-15' },
                      },
                    },
                  }
                : card,
            );
          }
          return undefined;
        },
        shouldFail: (id) => id === 'c',
      });
      const priorDc = createDateChange(priorBoard.board);
      priorDc.setAutoShift(true);
      priorDc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(priorDc.writing).toBe(0);
      });
      expect(priorBoard.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      // `b` rolls back to the fresh WS date (Nov 14..15), NOT the stale pre-root Nov 13..14!
      expect(priorBoard.dueOf('b')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(priorBoard.undo.canUndo).toBe(false);
    }
  });

  it('never lets a drag whose root write is in flight overwrite successors a later drag took over', async () => {
    function deferredGate() {
      let resolve!: () => void;
      const promise = new Promise<void>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    }
    // `a` 10..12 -> `b` 13..14 -> `c` 14..15 (FS). Drag 1 plans `a` 15..17, `b` 17..18, `c` 18..19.
    function chain(): Card[] {
      return [
        datedCard('a', { from: '2026-11-10', to: '2026-11-12' }),
        datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [relationLink('a', 'fs', 0)]),
        datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [relationLink('b', 'fs', 0)]),
      ];
    }
    function fromIs(value: PropertyValue | undefined, from: string): boolean {
      return typeof value === 'object' && 'from' in value && value.from === from;
    }
    /** Drag 1 moves `a` and stalls its root write; Drag 2 moves `b` to 20..21 before `a` lands. */
    async function overlap(shouldFail?: UndoBoardOptions['shouldFail']) {
      const aGate = deferredGate();
      const aStarted = deferredGate();
      let aCalls = 0;
      const built = buildUndoBoard(chain(), {
        beforeWrite: (id) => {
          if (id === 'a' && ++aCalls === 1) {
            aStarted.resolve();
            return aGate.promise;
          }
          return undefined;
        },
        shouldFail,
      });
      const dc = createDateChange(built.board);
      dc.setAutoShift(true);
      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await aStarted.promise;
      dc.drop('b', 'move', {
        first: '2026-11-20' as CalendarDate,
        last: '2026-11-21' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dc.writing).toBe(1);
      });
      const afterDrag2 = { b: built.dueOf('b'), c: built.dueOf('c'), status: dc.status };
      aGate.resolve();
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      // Drag 1's plan: `b` 17..18 and `c` 18..19; no other write lands on those days.
      const drag1Successors = built.writes.filter(
        (write) =>
          (write.cardId === 'b' && fromIs(write.value, '2026-11-17')) ||
          (write.cardId === 'c' && fromIs(write.value, '2026-11-18')),
      );
      return { ...built, dc, afterDrag2, drag1Successors };
    }

    // ADV-3: Drag 2 committed `b` 20..21 and `c` 21..22; Drag 1's stale plan never writes them.
    {
      const run = await overlap();
      expect(run.afterDrag2).toEqual({
        b: { from: '2026-11-20', to: '2026-11-21' },
        c: { from: '2026-11-21', to: '2026-11-22' },
        status: 'Auto-shifted 1 dependent card.',
      });
      expect(run.drag1Successors).toEqual([]);
      expect(run.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(run.dueOf('b')).toEqual({ from: '2026-11-20', to: '2026-11-21' });
      expect(run.dueOf('c')).toEqual({ from: '2026-11-21', to: '2026-11-22' });
      expect(run.dc.status).toBe('Auto-shifted 1 dependent card.');
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(run.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(run.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(run.undo.canUndo).toBe(false);
    }

    // ADV-2: Drag 1's `c` 18..19 would be refused, but Drag 1 no longer sends it at all, so
    // nothing rolls back: `b`/`c` keep Drag 2's dates and `a` keeps Drag 1's, each undoable.
    {
      const run = await overlap((id, value) => id === 'c' && fromIs(value, '2026-11-18'));
      expect(run.drag1Successors).toEqual([]);
      expect(run.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(run.dueOf('b')).toEqual({ from: '2026-11-20', to: '2026-11-21' });
      expect(run.dueOf('c')).toEqual({ from: '2026-11-21', to: '2026-11-22' });
      await run.undo.undo();
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(run.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(run.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(run.undo.canUndo).toBe(false);
    }

    // Drag 2 itself fails (`c` 21..22 refused) and rolls `b` back: `b`/`c` still belong to the
    // later gesture, so Drag 1 leaves them where its rollback put them (the late arrow shows the
    // violation) and one Undo takes `a` back.
    {
      const run = await overlap((id, value) => id === 'c' && fromIs(value, '2026-11-21'));
      expect(run.afterDrag2).toEqual({
        b: { from: '2026-11-13', to: '2026-11-14' },
        c: { from: '2026-11-14', to: '2026-11-15' },
        status: '',
      });
      expect(run.drag1Successors).toEqual([]);
      expect(run.dueOf('a')).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(run.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(run.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(run.dc.status).toBe('');
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(run.undo.canUndo).toBe(false);
    }
  });

  it('decides rollback by date value and recovers successors when a remote edit moves the root', async () => {
    function deferredGate() {
      let resolve!: () => void;
      const promise = new Promise<void>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    }
    function chain(): Card[] {
      return [
        datedCard('a', { from: '2026-11-10', to: '2026-11-12' }),
        datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [relationLink('a', 'fs', 0)]),
        datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [relationLink('b', 'fs', 0)]),
      ];
    }
    function remoteEdit(cards: Card[], cardId: string, change: (card: Card) => Card): Card[] {
      return cards.map((card) =>
        card.id === cardId ? { ...change(card), updatedAt: card.updatedAt + 50 } : card,
      );
    }

    // CDX-A: a remote title rename on committed `b` while `c` is pending; `c` is refused.
    // `b`'s date still is the cascade's, so it rolls back, and the remote title stays.
    {
      const cGate = deferredGate();
      const cStarted = deferredGate();
      const built = buildUndoBoard(chain(), {
        beforeWrite: (id) => {
          if (id !== 'c') return undefined;
          cStarted.resolve();
          return cGate.promise;
        },
        shouldFail: (id) => id === 'c',
      });
      const dc = createDateChange(built.board);
      dc.setAutoShift(true);
      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await cStarted.promise;
      // Let `b`'s write settle (its rollback snapshot taken) before the remote rename lands.
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(built.dueOf('b')).toEqual({ from: '2026-11-17', to: '2026-11-18' });
      built.store.cards = remoteEdit(built.store.cards, 'b', (card) => ({
        ...card,
        title: 'B renamed remotely',
      }));
      cGate.resolve();
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      expect(built.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(built.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(built.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(built.store.card('b')?.title).toBe('B renamed remotely');
      expect(dc.status).toBe('');
      expect(built.undo.canUndo).toBe(false);
    }

    // CDX-B: a remote move of root `a` to 05..07 while `b` is pending; every successor write
    // succeeds. The remote root date stays, and the successors it no longer justifies go back.
    {
      const bGate = deferredGate();
      const bStarted = deferredGate();
      const built = buildUndoBoard(chain(), {
        beforeWrite: (id) => {
          if (id !== 'b') return undefined;
          bStarted.resolve();
          return bGate.promise;
        },
      });
      const dc = createDateChange(built.board);
      dc.setAutoShift(true);
      dc.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await bStarted.promise;
      built.store.cards = remoteEdit(built.store.cards, 'a', (card) => ({
        ...card,
        fields: {
          ...card.fields,
          properties: {
            ...card.fields.properties,
            [DUE.id]: { from: '2026-11-05', to: '2026-11-07' },
          },
        },
      }));
      bGate.resolve();
      await vi.waitFor(() => {
        expect(dc.writing).toBe(0);
      });
      expect(built.dueOf('a')).toEqual({ from: '2026-11-05', to: '2026-11-07' });
      expect(built.dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-14' });
      expect(built.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
      expect(dc.status).toBe('');
      expect(built.undo.canUndo).toBe(false);
    }
  });

  it('rolls back untouched writes and drops overwritten step when a remote edit moves a committed successor', async () => {
    let releaseC!: () => void;
    const cGate = new Promise<void>((res) => {
      releaseC = res;
    });
    let markCStarted!: () => void;
    const cStarted = new Promise<void>((res) => {
      markCStarted = res;
    });
    const cards: Card[] = [
      datedCard('a', { from: '2026-11-10', to: '2026-11-12' }),
      datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [relationLink('a', 'fs', 0)]),
      datedCard('c', { from: '2026-11-14', to: '2026-11-15' }, [relationLink('b', 'fs', 0)]),
    ];
    const built = buildUndoBoard(cards, {
      beforeWrite: (id) => {
        if (id !== 'c') return undefined;
        markCStarted();
        return cGate;
      },
    });
    const dc = createDateChange(built.board);
    dc.setAutoShift(true);
    dc.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await cStarted;
    // Let `b`'s write commit (`17..18`) while `c` is still pending, then apply a remote WS move on `b`.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(built.dueOf('b')).toEqual({ from: '2026-11-17', to: '2026-11-18' });
    built.store.cards = built.store.cards.map((card) =>
      card.id === 'b'
        ? {
            ...card,
            updatedAt: card.updatedAt + 50,
            fields: {
              ...card.fields,
              properties: {
                ...card.fields.properties,
                [DUE.id]: { from: '2026-11-22', to: '2026-11-23' },
              },
            },
          }
        : card,
    );
    releaseC();
    await vi.waitFor(() => {
      expect(dc.writing).toBe(0);
    });
    expect(built.dueOf('a')).toEqual({ from: '2026-11-10', to: '2026-11-12' });
    expect(built.dueOf('b')).toEqual({ from: '2026-11-22', to: '2026-11-23' });
    expect(built.dueOf('c')).toEqual({ from: '2026-11-14', to: '2026-11-15' });
    expect(dc.status).toBe('');
    expect(built.undo.canUndo).toBe(false);
  });
});
