/**
 * What is done on a canvas and how it is written and taken back
 * (lib/features/canvas/whiteboard.svelte.ts, canvas-state.svelte.ts,
 * canvas-writes.ts), on the backend in memory: a frame dragged by the pointer
 * takes along what it holds, undo takes back the last thing done and nothing
 * another person did, and words that were refused are not lost.
 */
import type { NodeChangeset } from '@xyflow/svelte';
import { afterEach, expect, it, vi } from 'vitest';

import { CanvasState } from '$lib/features/canvas/canvas-state.svelte.ts';
import { Whiteboard } from '$lib/features/canvas/whiteboard.svelte.ts';
import type { CanvasItem } from '$lib/logic/canvas-items.ts';
import type { BoardView } from '$lib/logic/wire.ts';

import { openFirstBoard, settle } from '../../state/support.ts';

const NOTE: CanvasItem = { kind: 'sticky', x: 10, y: 60, width: 200, height: 160, text: 'Idea' };
const FRAME: CanvasItem = {
  kind: 'frame',
  ...{ x: 0, y: 0, width: 400, height: 300 },
  title: '',
  order: 0,
};
const use = { writes: true, reached: true };

afterEach(() => {
  vi.restoreAllMocks();
});

async function openWhiteboard() {
  const { board, backend, workspace, other, world } = await openFirstBoard();
  const members = world.members.get(board.boardId) ?? [];
  world.members.set(
    board.boardId,
    members.map((one) => (one.userId === other.userId ? { ...one, role: 'editor' } : one)),
  );
  const canvasItems = { note: NOTE, frame: FRAME };
  const made = await board.createView({
    title: 'Plane',
    fields: { ...board.views[0]?.fields, viewType: 'canvas', canvasItems } as BoardView['fields'],
  });
  const view = () => {
    const now = made && board.view(made.id);
    if (!now) throw new Error('the canvas view is not there');
    return now;
  };
  const canvas = new CanvasState(() => ({ board, view: view(), cards: [] }));
  const whiteboard = new Whiteboard(
    canvas,
    () => [],
    () => use,
    'u',
  );
  const note = () => view().fields.canvasItems?.note as CanvasItem;
  /** What Svelte Flow tells of in one go. */
  const told = (...changes: ReturnType<NodeChangeset['toArray']>) => {
    whiteboard.nodesChanged({ toArray: () => changes } as unknown as NodeChangeset);
  };
  return { board, backend, other, workspace, view, canvas, whiteboard, note, told };
}

it('takes along what lies in a frame that a press selects and a drag then moves', async () => {
  const { canvas, whiteboard, view, told } = await openWhiteboard();
  const drag = (x: number, dragging: boolean) => {
    told({ type: 'position', id: 'frame', position: { x, y: 5 }, dragging });
  };
  // Twice: the second drag goes from where the first one left them.
  for (const from of [0, 100]) {
    told({ type: 'select', id: 'frame', selected: true });
    whiteboard.dragBegan();
    drag(from + 40, true);
    expect(canvas.items.note).toMatchObject({ x: NOTE.x + from + 40, y: 65 });
    drag(from + 100, false);
  }
  whiteboard.nudge('frame', { x: 0, y: -1 }, false);
  await canvas.flush();
  const { frame, note } = view().fields.canvasItems as Record<string, CanvasItem>;
  expect([frame?.x, note?.x, (note?.y ?? 0) - (frame?.y ?? 0)]).toEqual([200, 210, 60]);
  expect(frame?.y).toBeLessThan(5);
});

it('takes back an edit from what it was written over, and so again once it is done again', async () => {
  const { backend, other, board, canvas, workspace, note, view } = await openWhiteboard();
  const send = backend.patchView.bind(backend);
  /** Another person moves the note as the next write is on its way: it is refused, and sent again. */
  const moveMeanwhile = (x: number) => {
    vi.spyOn(backend, 'patchView').mockImplementationOnce(async (...write) => {
      const canvasItems = { ...view().fields.canvasItems, note: { ...note(), x } };
      await other.patchView(board.boardId, view().id, { updatedFields: { canvasItems } });
      return send(...write);
    });
  };
  moveMeanwhile(30);
  await canvas.edit({ items: { note: { x: 50 } } }, 'moveCanvasCards');
  expect(note().x).toBe(50);
  await workspace.undoLast();
  expect(note().x).toBe(30);
  moveMeanwhile(70);
  await workspace.redoLast();
  expect(note().x).toBe(50);
  await workspace.undoLast();
  expect(note().x).toBe(70);
});

it('takes back a step of the keys that is not written yet, not what was done before it', async () => {
  const { canvas, whiteboard, workspace, note } = await openWhiteboard();
  await whiteboard.write('note', 'text', 'Better');
  whiteboard.nudge('note', { x: 1, y: 0 }, false);
  expect(canvas.items.note?.x).toBeGreaterThan(NOTE.x);
  await workspace.undoLast();
  await settle();
  expect(note()).toEqual({ ...NOTE, text: 'Better' });
  expect(canvas.items.note).toEqual(note());
  await workspace.undoLast();
  expect(note()).toEqual(NOTE);
});

it('opens the field again with the words that were refused, until they are written', async () => {
  const { backend, workspace, whiteboard, note } = await openWhiteboard();
  const report = vi.spyOn(workspace, 'report').mockImplementation(() => undefined);
  const offline = () =>
    vi.spyOn(backend, 'patchView').mockRejectedValueOnce(new Error('the network is away'));
  offline();
  whiteboard.editing = 'note';
  await whiteboard.write('note', 'text', 'Long thoughts');
  expect(report).toHaveBeenCalledOnce();
  expect([whiteboard.editing, whiteboard.drafts.get('note')]).toEqual(['note', 'Long thoughts']);
  expect(note()).toEqual(NOTE);
  await whiteboard.write('note', 'text', 'Long thoughts');
  expect(note()).toEqual({ ...NOTE, text: 'Long thoughts' });
  expect([whiteboard.editing, whiteboard.drafts.size]).toEqual([undefined, 0]);
  // One who writes elsewhere by then goes on there: the words wait in their own field.
  offline();
  const refused = whiteboard.write('note', 'text', 'More');
  whiteboard.editing = 'frame';
  await refused;
  expect([whiteboard.editing, whiteboard.drafts.get('note')]).toEqual(['frame', 'More']);
  whiteboard.leave('note');
  expect(whiteboard.drafts.size).toBe(0);
});
