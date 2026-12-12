/**
 * Cards moved on a canvas view (lib/features/canvas/canvas-state.svelte.ts,
 * canvas-writes.ts), on the backend in memory: two editors who read the view
 * at once and move a card each keep both moves, the second written over the
 * first once it is told the view changed (409); undo takes back the reader's
 * own move and leaves the other's. Where the plane is looked at from is each
 * device's own, by reader and view: kept as it moves, for any reader with an
 * account, read back when the canvas opens again, by them alone, never
 * written back after signing out forgot it, in this tab or another, and
 * never written to the view, so that two editors' pans of one canvas move
 * neither's.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { storedPositions } from '$lib/features/canvas/canvas.ts';
import { CanvasState } from '$lib/features/canvas/canvas-state.svelte.ts';
import type { Viewport } from '$lib/logic/viewport.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import { isBackendError } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';

import { forgetUnscoped, forgetUser } from '../../src/app/last-workspace.ts';
import { memoryStorage } from '../../src/editor-frame/storage.ts';
import { openFirstBoard, settle, boardOpened } from './support.ts';

/** The canvas of the view `viewId` of `board`, as CanvasView makes it. */
function canvasOf(board: BoardStore, viewId: string): CanvasState {
  return new CanvasState(() => {
    const view = board.view(viewId);
    if (!view) throw new Error(`no view ${viewId}`);
    return { board, view, cards: board.cards };
  });
}

/** What `backend` answered each view write with, in order: 200, or the status refused. */
function answersOf(backend: MemoryBackend): number[] {
  const answered: number[] = [];
  const send = backend.patchView.bind(backend);
  backend.patchView = async (...args: Parameters<MemoryBackend['patchView']>) => {
    try {
      const view = await send(...args);
      answered.push(200);
      return view;
    } catch (error) {
      answered.push(isBackendError(error) ? error.status : -1);
      throw error;
    }
  };
  return answered;
}

async function storedPlaces(
  backend: MemoryBackend,
  boardId: string,
  viewId: string,
): Promise<unknown> {
  const views: BoardView[] = await backend.views(boardId);
  return views.find((view) => view.id === viewId)?.fields.canvasPositions;
}

/**
 * The first board of the seed with a canvas view, open for its owner and for the other
 * member, made an editor of it, in a workspace of their own: what `act` does with it,
 * before the other's workspace is closed.
 */
async function withTwoEditorsOnACanvas(
  act: (two: {
    mine: Awaited<ReturnType<typeof openFirstBoard>>;
    theirBoard: BoardStore;
    plane: BoardView;
  }) => Promise<void>,
): Promise<void> {
  const mine = await openFirstBoard();
  const boardId = mine.board.boardId;
  mine.world.members.set(
    boardId,
    (mine.world.members.get(boardId) ?? []).map((member) =>
      member.userId === mine.other.userId ? { ...member, role: 'editor' } : member,
    ),
  );
  const plane = await mine.board.createView({
    title: 'Plane',
    fields: { ...mine.board.views[0]?.fields, viewType: 'canvas' } as BoardView['fields'],
  });
  if (!plane) throw new Error('the canvas view was not made');
  const theirWorkspace = new Workspace({ backend: mine.other, locale: () => 'en' });
  try {
    await theirWorkspace.load();
    const theirBoard = await boardOpened(theirWorkspace, boardId);
    await settle();
    expect(theirBoard.view(plane.id)).toBeDefined();
    await act({ mine, theirBoard, plane });
  } finally {
    theirWorkspace.close();
  }
}

describe('cards moved on a canvas by two editors at once', () => {
  it('keeps both moves, and undo takes back only the reader’s own', async () => {
    await withTwoEditorsOnACanvas(async ({ mine, theirBoard, plane }) => {
      const boardId = mine.board.boardId;
      const [first, second] = mine.board.cards.map((card) => card.id);
      if (!first || !second) throw new Error('the board has fewer than two cards');

      // Each write takes a moment: both are sent from the same reading of the view.
      mine.backend.latency = 5;
      mine.other.latency = 5;
      const myAnswers = answersOf(mine.backend);
      const theirAnswers = answersOf(mine.other);
      const myCanvas = canvasOf(mine.board, plane.id);
      const theirCanvas = canvasOf(theirBoard, plane.id);
      myCanvas.move(first, { x: 100, y: 100 });
      theirCanvas.move(second, { x: 200, y: 200 });
      await Promise.all([myCanvas.flush(), theirCanvas.flush()]);
      await settle();

      const both = { [first]: { x: 100, y: 100 }, [second]: { x: 200, y: 200 } };
      expect(await storedPlaces(mine.backend, boardId, plane.id)).toEqual(both);
      // One of the two was told the view had changed, and wrote again over the other's.
      expect([...myAnswers, ...theirAnswers].sort()).toEqual([200, 200, 409]);
      expect(storedPositions(mine.board.view(plane.id)?.fields.canvasPositions)).toEqual(both);
      expect(storedPositions(theirBoard.view(plane.id)?.fields.canvasPositions)).toEqual(both);
      expect(myCanvas.laid.get(first)).toEqual(both[first]);
      expect(theirCanvas.laid.get(first)).toEqual(both[first]);
      expect(theirCanvas.laid.get(second)).toEqual(both[second]);

      // Undo: my card goes back to no place, theirs stays where they put it.
      await mine.workspace.undo.undo();
      await settle();
      expect(await storedPlaces(mine.backend, boardId, plane.id)).toEqual({
        [second]: both[second],
      });
    });
  });
});

/** What `act` does on the device whose storage is `device`: the browser's own again after. */
function onDevice<T>(device: Storage, act: () => T): T {
  vi.stubGlobal('localStorage', device);
  try {
    return act();
  } finally {
    vi.unstubAllGlobals();
  }
}

/** The device signed in as `reader`, as the workspace shell notes it (lib/state/view-looks.ts). */
const signedInAs = (reader: string): void => {
  localStorage.setItem('fvoci:view:reader', reader);
};

/** Where this device keeps where `reader` looked at the canvas `viewId` from. */
const keptAt = (reader: string, viewId: string): string =>
  `fvoci:view:${reader}:canvas-viewport:${viewId}`;

/** The keys of the ways of looking this device keeps, and who it is signed in as. */
const viewKeys = (): string[] =>
  Object.keys(localStorage)
    .filter((key) => key.startsWith('fvoci:view:'))
    .sort();

describe('where a canvas is looked at from', () => {
  beforeEach(() => {
    localStorage.clear();
    signedInAs('u1');
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  /**
   * A canvas view of a board whose writes go to `writeView`, for `reader`
   * (none: a public link) who may change it or not.
   */
  function standIn(canEdit: boolean, reader: string | null = 'u1') {
    const writeView = vi.fn(() => Promise.resolve());
    const views = new Map(
      ['plane', 'other'].map((id) => [
        id,
        { id, title: id, fields: { viewType: 'canvas' } } as BoardView,
      ]),
    );
    const board = {
      workspace: { report: vi.fn(), me: reader === null ? undefined : { id: reader } },
      canEdit,
      // Not joined to the open board yet: looking around joins nobody.
      joinsOnWrite: true,
      realCards: [],
      cards: [],
      board: undefined,
      view: (id: string) => views.get(id),
      writeView,
    } as unknown as BoardStore;
    const open = (id: string) => canvasOf(board, id);
    return { open, writeView };
  }

  it('is kept on the device for the view as it moves, and the view opens there again', () => {
    for (const canEdit of [true, false]) {
      localStorage.clear();
      signedInAs('u1');
      const { open, writeView } = standIn(canEdit);
      const canvas = open('plane');
      // Seen first on this device: none, and the canvas fits its cards to the screen.
      expect(canvas.viewport).toBeUndefined();
      canvas.look({ x: 10.4, y: 20, zoom: 1.23456 });
      const kept: Viewport = { x: 10, y: 20, zoom: 1.23456 };
      expect(JSON.parse(localStorage.getItem(keptAt('u1', 'plane')) ?? 'null')).toEqual(kept);
      expect(open('plane').viewport, `canEdit ${String(canEdit)}`).toEqual(kept);
      // Another view of the board opens where it opens, and a fit to the screen at first sight
      // is not kept: the next opening fits again, to the cards there are then.
      const other = open('other');
      expect(other.viewport).toBeUndefined();
      other.look({ x: 1, y: 1, zoom: 1 }, false);
      expect(localStorage.getItem(keptAt('u1', 'other'))).toBeNull();
      // The last look is the one kept, though the canvas is left at once.
      canvas.look({ x: 30, y: 20, zoom: 2 });
      canvas.close();
      expect(open('plane').viewport).toEqual({ x: 30, y: 20, zoom: 2 });
      expect(writeView).not.toHaveBeenCalled();
    }
  });

  it('is kept again where it is not kept now: storage refused it, or another tab kept its own', () => {
    const { open } = standIn(true);
    const fit = { x: 40, y: 30, zoom: 1 };
    const kept = (): unknown => JSON.parse(localStorage.getItem(keptAt('u1', 'plane')) ?? 'null');
    const mine = open('plane');
    // Storage full for a moment: the fit is not kept, and kept when it is asked for again.
    vi.spyOn(Storage.prototype, 'setItem').mockImplementationOnce(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    mine.look(fit);
    expect(kept()).toBeNull();
    mine.look(fit);
    expect(kept()).toEqual(fit);
    // The same view in another tab keeps its own look; the same fit asked for here again wins.
    open('plane').look({ x: -5, y: -5, zoom: 3 });
    mine.look(fit);
    expect(kept()).toEqual(fit);
  });

  it('opens as one seen first where what the device kept is no viewport', () => {
    const { open } = standIn(true);
    for (const kept of ['not json', '{"x":1,"y":2}', '{"x":"1","y":2,"zoom":1}', '[1,2,1]']) {
      localStorage.setItem(keptAt('u1', 'plane'), kept);
      expect(open('plane').viewport, kept).toBeUndefined();
    }
  });

  it('goes with how the reader looked at every view when they sign out or their account goes', async () => {
    vi.useFakeTimers();
    const { open } = standIn(true);
    const calendar = 'fvoci:view:u1:calendar-scale:cal';
    const forgetMine = (): void => {
      forgetUser('u1');
    };
    for (const forget of [forgetUnscoped, forgetMine]) {
      signedInAs('u1');
      const canvas = open('plane');
      canvas.look({ x: 5, y: 5, zoom: 1 });
      expect(open('plane').viewport).toEqual({ x: 5, y: 5, zoom: 1 });
      localStorage.setItem(calendar, 'week');
      localStorage.setItem('fvoci:locale', 'ko');
      forget();
      // The canvas goes after the session did (signed out, or a session over): nothing of it
      // is kept back, then or a moment later.
      canvas.close();
      await vi.advanceTimersByTimeAsync(1000);
      expect(open('plane').viewport).toBeUndefined();
      expect(localStorage.getItem(calendar)).toBeNull();
      expect(localStorage.getItem('fvoci:locale')).toBe('ko');
    }
  });

  it('keeps nothing more once the session it was opened in is over, in this tab or another', () => {
    const forgetMine = (): void => {
      forgetUser('u1');
    };
    for (const forget of [forgetUnscoped, forgetMine]) {
      signedInAs('u1');
      const { open } = standIn(true);
      const canvas = open('plane');
      canvas.look({ x: 5, y: 5, zoom: 1 });
      expect(viewKeys()).toEqual(['fvoci:view:reader', keptAt('u1', 'plane')]);
      // Another tab signs out, or ends with the session, or the account goes: this one, still
      // showing the canvas, looks on and is left.
      forget();
      canvas.look({ x: 7, y: 7, zoom: 1 });
      canvas.close();
      expect(viewKeys()).toEqual([]);
      // Someone else signs in on this device: the tab of the session over keeps nothing still.
      signedInAs('u2');
      canvas.look({ x: 9, y: 9, zoom: 1 });
      expect(viewKeys()).toEqual(['fvoci:view:reader']);
      expect(standIn(true, 'u2').open('plane').viewport).toBeUndefined();
    }
  });

  it('is the reader’s own: another account on the device reads none of it, nor keeps it for them', () => {
    const look = { x: 5, y: 5, zoom: 2 };
    standIn(true, 'u1').open('plane').look(look);
    // Signed in as another without the device forgetting (its storage refused): theirs is none.
    signedInAs('u2');
    const theirs = standIn(true, 'u2').open('plane');
    expect(theirs.viewport).toBeUndefined();
    theirs.look({ x: 1, y: 1, zoom: 1 });
    signedInAs('u1');
    expect(standIn(true, 'u1').open('plane').viewport).toEqual(look);
    expect(viewKeys()).toEqual(['fvoci:view:reader', keptAt('u1', 'plane'), keptAt('u2', 'plane')]);
    // A reader without an account (a public link) keeps it for the visit alone.
    const visitor = standIn(false, null).open('plane');
    expect(visitor.viewport).toBeUndefined();
    visitor.look({ x: 3, y: 3, zoom: 1 });
    expect(visitor.viewport).toEqual({ x: 3, y: 3, zoom: 1 });
    expect(viewKeys()).toEqual(['fvoci:view:reader', keptAt('u1', 'plane'), keptAt('u2', 'plane')]);
  });

  it('of two editors on their own devices moves neither’s, and each opens where they left it', async () => {
    await withTwoEditorsOnACanvas(async ({ mine, theirBoard, plane }) => {
      const myAnswers = answersOf(mine.backend);
      const theirAnswers = answersOf(mine.other);
      const myDevice = memoryStorage();
      const theirDevice = memoryStorage();
      onDevice(myDevice, () => {
        signedInAs(mine.board.workspace.me?.id ?? '');
      });
      onDevice(theirDevice, () => {
        signedInAs(theirBoard.workspace.me?.id ?? '');
      });
      const myLook = { x: -120, y: 40, zoom: 2 };
      const theirLook = { x: 300, y: -80, zoom: 0.5 };
      const myCanvas = onDevice(myDevice, () => canvasOf(mine.board, plane.id));
      const theirCanvas = onDevice(theirDevice, () => canvasOf(theirBoard, plane.id));
      onDevice(myDevice, () => {
        myCanvas.look(myLook);
        myCanvas.close();
      });
      onDevice(theirDevice, () => {
        theirCanvas.look(theirLook);
        theirCanvas.close();
      });
      await settle();

      expect(myCanvas.viewport).toEqual(myLook);
      expect(theirCanvas.viewport).toEqual(theirLook);
      // Nothing of it was written: the view holds no viewport, stored or as either reads it.
      expect([...myAnswers, ...theirAnswers]).toEqual([]);
      const stored = (await mine.backend.views(mine.board.boardId)).find(
        (view) => view.id === plane.id,
      );
      for (const fields of [
        stored?.fields,
        mine.board.view(plane.id)?.fields,
        theirBoard.view(plane.id)?.fields,
      ]) {
        expect(fields).toBeDefined();
        expect(fields).not.toHaveProperty('canvasViewport');
      }
      // Opened again, as after a reload: each where they left it.
      expect(onDevice(myDevice, () => canvasOf(mine.board, plane.id).viewport)).toEqual(myLook);
      expect(onDevice(theirDevice, () => canvasOf(theirBoard, plane.id).viewport)).toEqual(
        theirLook,
      );
    });
  });
});
