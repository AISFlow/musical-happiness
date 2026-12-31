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

type Built = ReturnType<typeof buildUndoBoard>;
type DateChange = ReturnType<typeof createDateChange>;

const day = (of: number): CalendarDate => `2026-11-${String(of).padStart(2, '0')}` as CalendarDate;
/** A due date in November 2026, the month of every test here: a day, or from one to another. */
const nov = (from: number, to?: number): PropertyValue =>
  to === undefined ? { from: day(from) } : { from: day(from), to: day(to) };
const startsOn = (value: PropertyValue | undefined, of: number): boolean =>
  typeof value === 'object' && 'from' in value && value.from === day(of);

/** `a` 10..12, then `b` 13..14, then `c` 14..15: each begins once the one before it has ended. */
const chain = (): Card[] => [
  datedCard('a', nov(10, 12)),
  datedCard('b', nov(13, 14), [relationLink('a', 'fs', 0)]),
  datedCard('c', nov(14, 15), [relationLink('b', 'fs', 0)]),
];
/** Where `chain` puts each of its cards. */
const [A, B, C] = [nov(10, 12), nov(13, 14), nov(14, 15)];

/** The due dates of the cards the letters of `ids` name, in turn. */
const dues = (built: Pick<Built, 'dueOf'>, ids = 'abc'): (PropertyValue | undefined)[] =>
  Array.from(ids, (id) => built.dueOf(id));

/** The date changes of a chart of the board, which move what depends on a card with it. */
function shifting(built: Built): DateChange {
  const dc = createDateChange(built.board);
  dc.setAutoShift(true);
  return dc;
}

/** Drags a card to the days `first`..`last` of the month. */
function drag(dc: DateChange, id: string, first: number, last: number): void {
  dc.drop(id, 'move', { first: day(first), last: day(last) });
}

/** Waits until nothing is being written any more. */
const written = (dc: DateChange): Promise<void> =>
  vi.waitFor(() => {
    expect(dc.writing).toBe(0);
  });

/**
 * A `beforeWrite` that holds a write of the card `id` until `release`: every one that comes
 * before it, or the first alone. `started` ends when one is held.
 */
function holding(id: string, which: 'each' | 'first' = 'each') {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let begin!: () => void;
  const started = new Promise<void>((resolve) => {
    begin = resolve;
  });
  let calls = 0;
  const beforeWrite: UndoBoardOptions['beforeWrite'] = (cardId) => {
    if (cardId !== id || (++calls > 1 && which === 'first')) return undefined;
    begin();
    return gate;
  };
  return { beforeWrite, started, release };
}

/** What somebody else wrote reaches the board: a card changed, `later` after its last write. */
function remotely(built: Built, id: string, later: number, change: (card: Card) => Card): void {
  built.store.cards = built.store.cards.map((card) =>
    card.id === id ? { ...change(card), updatedAt: card.updatedAt + later } : card,
  );
}
/** The change of a card's due date alone. */
const dueIs =
  (due: PropertyValue) =>
  (card: Card): Card => ({
    ...card,
    fields: { ...card.fields, properties: { ...card.fields.properties, [DUE.id]: due } },
  });

describe('Gantt Auto-shift rollback and concurrent edits', () => {
  it('prevents partial-failure drift when root or a successor write fails, with clean Undo/Redo', async () => {
    // Case 1: root fails -> successors are never even written, undo stack stays empty
    const rootFail = buildUndoBoard(chain().slice(0, 2), { shouldFail: (id) => id === 'a' });
    const dc1 = shifting(rootFail);
    drag(dc1, 'a', 15, 17);
    await written(dc1);
    expect(rootFail.writes.map((w) => w.cardId)).toEqual(['a']);
    expect(dues(rootFail, 'ab')).toEqual([A, B]);
    expect(dc1.status).toBe('');
    expect(rootFail.undo.canUndo).toBe(false);

    // Case 2: root and `b` succeed, `c` fails -> `a` and `b` roll back cleanly; undo/redo stay consistent
    const partial = buildUndoBoard(chain(), {
      shouldFail: (id, value) => id === 'c' && value !== undefined,
    });
    const dc2 = shifting(partial);
    drag(dc2, 'a', 15, 17);
    await written(dc2);
    expect(dues(partial)).toEqual([A, B, C]);
    expect(dc2.status).toBe('');
    expect(partial.undo.canUndo).toBe(false);
    expect(partial.undo.canRedo).toBe(false);

    // Undo and Redo must NEVER resurrect a half-shifted state
    await partial.undo.undo();
    expect(dues(partial, 'ab')).toEqual([A, B]);
    await partial.undo.redo();
    expect(dues(partial, 'ab')).toEqual([A, B]);
  });

  it('invalidates stale rollback on concurrent drag or remote WebSocket update and leaves no aborted UndoManager step', async () => {
    // 1. Prior user edit + remote WebSocket update arriving on `b` before `c` fails:
    //    `a` rolls back, remote WS value on `b` stays intact, and prior undo entry stays on top.
    const c1 = holding('c');
    const wsBoard = buildUndoBoard([datedCard('p', nov(1)), ...chain()], {
      beforeWrite: c1.beforeWrite,
      shouldFail: (id, value) => id === 'c' && value !== undefined,
    });
    const wsDc = createDateChange(wsBoard.board);

    // Record a real user edit before the aborted auto-shift gesture.
    drag(wsDc, 'p', 3, 3);
    await written(wsDc);
    expect(wsBoard.dueOf('p')).toEqual(nov(3));
    expect(wsBoard.undo.canUndo).toBe(true);

    wsDc.setAutoShift(true);
    drag(wsDc, 'a', 15, 17);
    await c1.started;

    // Simulate a remote WebSocket update arriving for `b` while `c` is still in flight.
    remotely(wsBoard, 'b', 50, dueIs(nov(28)));
    c1.release();
    await written(wsDc);

    // `a` rolled back to Nov 10..12, `b` preserved remote WS Nov 28, and a single undo reverts `p`!
    expect(dues(wsBoard)).toEqual([A, nov(28), C]);
    await wsBoard.undo.undo();
    expect(dues(wsBoard, 'pb')).toEqual([nov(1), nov(28)]);
    expect(wsBoard.undo.canUndo).toBe(false);

    // 2. Concurrent second drag arriving before Drag 1's failing `c` settles:
    //    Drag 1's rollback must NOT overwrite Drag 2's state or status.
    const drag1C = holding('c', 'first');
    const raceBoard = buildUndoBoard(chain(), {
      beforeWrite: drag1C.beforeWrite,
      shouldFail: (id, value) => id === 'c' && startsOn(value, 18),
    });
    const raceDc = shifting(raceBoard);

    // Drag 1: move `a` to Nov 15..17 (`c` will stall and fail)
    drag(raceDc, 'a', 15, 17);
    await drag1C.started;

    // Drag 2: user immediately drags `a` further to Nov 22..24 (succeeds!)
    drag(raceDc, 'a', 22, 24);
    await vi.waitFor(() => {
      expect(raceBoard.dueOf('c')).toEqual(nov(25, 26));
    });

    // Now Drag 1's `c` fails late: must NOT roll back `a`, `b`, `c` or clear Drag 2's status!
    drag1C.release();
    await written(raceDc);
    expect(dues(raceBoard)).toEqual([nov(22, 24), nov(24, 25), nov(25, 26)]);
    expect(raceDc.status).toBe('Auto-shifted 2 dependent cards.');

    // (b) 2x `undo.undo()` walks back through Drag 2 AND Drag 1's preserved steps to initial Nov 10..15!
    await raceBoard.undo.undo();
    expect(dues(raceBoard)).toEqual([nov(15, 17), nov(17, 18), C]);
    expect(raceBoard.undo.canUndo).toBe(true);
    await raceBoard.undo.undo();
    expect(dues(raceBoard)).toEqual([A, B, C]);
    expect(raceBoard.undo.canUndo).toBe(false);
  });

  it('handles unrelated drags, root-superseded overlaps, partial revert failures, and concurrent WS prior/noop updates', async () => {
    // (a) Unrelated card `x` drag during failing `a -> b -> c` cascade still rolls back `a` & `b` and preserves `x`'s undo.
    {
      const c = holding('c');
      const boardA = buildUndoBoard([datedCard('x', nov(1)), ...chain()], {
        beforeWrite: c.beforeWrite,
        shouldFail: (id) => id === 'c',
      });
      const dc = shifting(boardA);
      drag(dc, 'a', 15, 17);
      await c.started;

      // Drag unrelated card `x` while `c` is still in flight (increments `#changeGen`, leaves `#cardGen` of `a`,`b`,`c` untouched)
      drag(dc, 'x', 5, 5);
      await vi.waitFor(() => {
        expect(boardA.dueOf('x')).toEqual(nov(5));
      });

      c.release();
      await written(dc);
      expect(dues(boardA, 'abcx')).toEqual([A, B, C, nov(5)]);
      expect(boardA.undo.canUndo).toBe(true);
      await boardA.undo.undo();
      expect(boardA.dueOf('x')).toEqual(nov(1));
      expect(boardA.undo.canUndo).toBe(false);
    }

    // (b2) Overlapping Drag 2 superseding Drag 1 while `rootCard` (`a`) is in flight preserves Drag 1's root step for 2x undo.
    {
      const a1 = holding('a', 'first');
      const boardB = buildUndoBoard(chain(), { beforeWrite: a1.beforeWrite });
      const dc = shifting(boardB);
      drag(dc, 'a', 15, 17);
      await a1.started;
      // Release `a` of Drag 1 right after Drag 2 starts and supersedes `a`!
      a1.release();
      drag(dc, 'a', 22, 24);
      await written(dc);
      expect(boardB.dueOf('a')).toEqual(nov(22, 24));
      await boardB.undo.undo();
      await boardB.undo.undo();
      expect(dues(boardB)).toEqual([A, B, C]);
    }

    // (c) Compensating revert write failure on `a` while `b`'s revert succeeds strips `b`'s step and keeps `a`'s step undoable.
    {
      const boardC = buildUndoBoard(chain(), {
        shouldFail: (id, value) => id === 'c' || (id === 'a' && startsOn(value, 10)),
      });
      const dc = shifting(boardC);
      drag(dc, 'a', 15, 17);
      await written(dc);
      // `b` reverted to Nov 13..14, `a`'s revert failed so `a` is still Nov 15..17 AND stays undoable!
      expect(dues(boardC)).toEqual([nov(15, 17), B, C]);
      expect(boardC.undo.canUndo).toBe(true);

      await boardC.undo.undo();
      expect(dues(boardC, 'ab')).toEqual([A, B]);
      expect(boardC.undo.canUndo).toBe(false);
    }

    // (d) While root `a` is in flight a remote WS moves `b`. Straight to the target Nov 17..18: it
    // is skipped as a no-op and NOT reverted. To a DIFFERENT date (Nov 14..15): that is `b`'s fresh
    // rollback `prior`, which it goes back to, NOT the stale pre-root Nov 13..14!
    for (const [from, to] of [
      [17, 18],
      [14, 15],
    ] as const) {
      const built = buildUndoBoard(chain(), {
        beforeWrite: (id) => {
          if (id === 'a') remotely(built, 'b', 10, dueIs(nov(from, to)));
          return undefined;
        },
        shouldFail: (id) => id === 'c',
      });
      const dc = shifting(built);
      drag(dc, 'a', 15, 17);
      await written(dc);
      expect(dues(built, 'ab'), `b moved to ${from}..${to}`).toEqual([A, nov(from, to)]);
      expect(built.undo.canUndo, `b moved to ${from}..${to}`).toBe(false);
    }
  });

  it('never lets a drag whose root write is in flight overwrite successors a later drag took over', async () => {
    /** Drag 1 moves `a` (planning `b` 17..18, `c` 18..19) and stalls its root write; Drag 2 moves `b` to 20..21 before `a` lands. */
    async function overlap(shouldFail?: UndoBoardOptions['shouldFail']) {
      const a = holding('a', 'first');
      const built = buildUndoBoard(chain(), { beforeWrite: a.beforeWrite, shouldFail });
      const dc = shifting(built);
      drag(dc, 'a', 15, 17);
      await a.started;
      drag(dc, 'b', 20, 21);
      await vi.waitFor(() => {
        expect(dc.writing).toBe(1);
      });
      const afterDrag2 = { b: built.dueOf('b'), c: built.dueOf('c'), status: dc.status };
      a.release();
      await written(dc);
      // Drag 1's plan: `b` 17..18 and `c` 18..19; no other write lands on those days.
      const drag1Successors = built.writes.filter(
        (write) =>
          (write.cardId === 'b' && startsOn(write.value, 17)) ||
          (write.cardId === 'c' && startsOn(write.value, 18)),
      );
      return { ...built, dc, afterDrag2, drag1Successors };
    }

    // ADV-3: Drag 2 committed `b` 20..21 and `c` 21..22; Drag 1's stale plan never writes them.
    {
      const run = await overlap();
      expect(run.afterDrag2).toEqual({
        b: nov(20, 21),
        c: nov(21, 22),
        status: 'Auto-shifted 1 dependent card.',
      });
      expect(run.drag1Successors).toEqual([]);
      expect(dues(run)).toEqual([nov(15, 17), nov(20, 21), nov(21, 22)]);
      expect(run.dc.status).toBe('Auto-shifted 1 dependent card.');
      await run.undo.undo();
      expect(dues(run)).toEqual([nov(15, 17), B, C]);
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual(A);
      expect(run.undo.canUndo).toBe(false);
    }

    // ADV-2: Drag 1's `c` 18..19 would be refused, but Drag 1 no longer sends it at all, so
    // nothing rolls back: `b`/`c` keep Drag 2's dates and `a` keeps Drag 1's, each undoable.
    {
      const run = await overlap((id, value) => id === 'c' && startsOn(value, 18));
      expect(run.drag1Successors).toEqual([]);
      expect(dues(run)).toEqual([nov(15, 17), nov(20, 21), nov(21, 22)]);
      await run.undo.undo();
      await run.undo.undo();
      expect(dues(run)).toEqual([A, B, C]);
      expect(run.undo.canUndo).toBe(false);
    }

    // Drag 2 itself fails (`c` 21..22 refused) and rolls `b` back: `b`/`c` still belong to the
    // later gesture, so Drag 1 leaves them where its rollback put them (the late arrow shows the
    // violation) and one Undo takes `a` back.
    {
      const run = await overlap((id, value) => id === 'c' && startsOn(value, 21));
      expect(run.afterDrag2).toEqual({ b: B, c: C, status: '' });
      expect(run.drag1Successors).toEqual([]);
      expect(dues(run)).toEqual([nov(15, 17), B, C]);
      expect(run.dc.status).toBe('');
      await run.undo.undo();
      expect(run.dueOf('a')).toEqual(A);
      expect(run.undo.canUndo).toBe(false);
    }
  });

  it('decides rollback by date value and recovers successors when a remote edit moves the root', async () => {
    // CDX-A: a remote title rename on committed `b` while `c` is pending; `c` is refused.
    // `b`'s date still is the cascade's, so it rolls back, and the remote title stays.
    {
      const c = holding('c');
      const built = buildUndoBoard(chain(), {
        beforeWrite: c.beforeWrite,
        shouldFail: (id) => id === 'c',
      });
      const dc = shifting(built);
      drag(dc, 'a', 15, 17);
      await c.started;
      // Let `b`'s write settle (its rollback snapshot taken) before the remote rename lands.
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(built.dueOf('b')).toEqual(nov(17, 18));
      remotely(built, 'b', 50, (card) => ({ ...card, title: 'B renamed remotely' }));
      c.release();
      await written(dc);
      expect(dues(built)).toEqual([A, B, C]);
      expect(built.store.card('b')?.title).toBe('B renamed remotely');
      expect(dc.status).toBe('');
      expect(built.undo.canUndo).toBe(false);
    }

    // CDX-B: a remote move of root `a` to 05..07 while `b` is pending; every successor write
    // succeeds. The remote root date stays, and the successors it no longer justifies go back.
    {
      const b = holding('b');
      const built = buildUndoBoard(chain(), { beforeWrite: b.beforeWrite });
      const dc = shifting(built);
      drag(dc, 'a', 15, 17);
      await b.started;
      remotely(built, 'a', 50, dueIs(nov(5, 7)));
      b.release();
      await written(dc);
      expect(dues(built)).toEqual([nov(5, 7), B, C]);
      expect(dc.status).toBe('');
      expect(built.undo.canUndo).toBe(false);
    }
  });

  it('rolls back untouched writes and drops overwritten step when a remote edit moves a committed successor', async () => {
    const c = holding('c');
    const built = buildUndoBoard(chain(), { beforeWrite: c.beforeWrite });
    const dc = shifting(built);
    drag(dc, 'a', 15, 17);
    await c.started;
    // Let `b`'s write commit (`17..18`) while `c` is still pending, then apply a remote WS move on `b`.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(built.dueOf('b')).toEqual(nov(17, 18));
    remotely(built, 'b', 50, dueIs(nov(22, 23)));
    c.release();
    await written(dc);
    expect(dues(built)).toEqual([A, nov(22, 23), C]);
    expect(dc.status).toBe('');
    expect(built.undo.canUndo).toBe(false);
  });
});
