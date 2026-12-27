/**
 * A canvas view as an editor uses it (lib/features/canvas/CanvasView.svelte),
 * on the backend in memory: what is added, written, joined, taken away and
 * undone is what the view stores; a frame takes along what it holds; words
 * are words, never markup; and a reader finds nothing to change it with.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import CanvasView from '$lib/features/canvas/CanvasView.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { storedEdges, storedItems, type CanvasItem } from '$lib/logic/canvas-items.ts';
import type { BoardView } from '$lib/logic/wire.ts';

import { openFirstBoard, settle } from '../../state/support.ts';

const NOTE: CanvasItem = { kind: 'sticky', x: 20, y: 400, width: 200, height: 160, text: '<b>x' };
const FRAME: CanvasItem = {
  kind: 'frame',
  ...{ x: 0, y: 380, width: 400, height: 300 },
  title: 'Intro',
  order: 0,
};

beforeEach(() => {
  void setLocale('en', { reload: false });
});
afterEach(() => {
  cleanup();
});

/** The first board of the seed with a canvas view of `fields`, drawn; `stored` is what it holds. */
async function openCanvas(fields: object = {}) {
  const opened = await openFirstBoard();
  const { board, workspace } = opened;
  const made = await board.createView({
    title: 'Plane',
    fields: { ...board.views[0]?.fields, viewType: 'canvas', ...fields } as BoardView['fields'],
  });
  const view = () => {
    const now = made && board.view(made.id);
    if (!now) throw new Error('the canvas view is not there');
    return now;
  };
  const props = { board, view: view(), cards: board.cards, onOpenCard: vi.fn() };
  const { rerender } = render(CanvasView, { props });
  const stored = async () => {
    await rerender({ view: view() });
    const { canvasItems, canvasEdges, canvasPositions = {} } = view().fields;
    return {
      items: storedItems(canvasItems),
      edges: storedEdges(canvasEdges),
      places: canvasPositions,
    };
  };
  return { ...opened, workspace, stored, onOpenCard: props.onOpenCard };
}

const focused = (testId: string, at = 0) => {
  const element = screen.getAllByTestId(testId)[at];
  if (!element) throw new Error(`no ${testId}`);
  element.focus();
  return element;
};

it('adds a note, keeps what is written in it as words, and undo takes it away', async () => {
  const { workspace, stored } = await openCanvas();
  await fireEvent.click(screen.getByTestId('canvas-add-sticky'));
  const field = await screen.findByLabelText('Write a note');
  await fireEvent.input(field, { target: { value: '<img src=x>' } });
  field.focus();
  await fireEvent.keyDown(field, { key: 'Escape' });
  await vi.waitFor(async () => {
    expect(Object.values((await stored()).items)).toMatchObject([
      { kind: 'sticky', text: '<img src=x>' },
    ]);
  });
  expect(screen.getByTestId('canvas-sticky').textContent).toContain('<img src=x>');
  expect(screen.getByTestId('canvas-sticky').querySelector('img')).toBeNull();
  await workspace.undoLast();
  await workspace.undoLast();
  expect((await stored()).items).toEqual({});
});

it('joins two selected elements, and an arrow goes with the note it is of', async () => {
  const { workspace, stored } = await openCanvas({ canvasItems: { note: NOTE } });
  await fireEvent.keyDown(focused('canvas-card'), { key: ' ' });
  await fireEvent.keyDown(focused('canvas-sticky'), { key: ' ' });
  await fireEvent.click(await screen.findByTestId('canvas-connect'));
  const [cardId] = screen.getAllByTestId('canvas-card').map((card) => card.dataset.canvasCard);
  await vi.waitFor(async () => {
    expect(Object.values((await stored()).edges)).toEqual([
      { from: cardId, to: 'note', toEnd: 'arrow' },
    ]);
  });
  await fireEvent.keyDown(focused('canvas-sticky'), { key: 'Delete' });
  await vi.waitFor(async () => {
    expect(await stored()).toMatchObject({ items: {}, edges: {} });
  });
  await settle();
  await workspace.undoLast();
  const back = await stored();
  expect([back.items, Object.keys(back.edges).length]).toEqual([{ note: NOTE }, 1]);
});

it('moves a frame with the keys and what lies in it along', async () => {
  const { stored } = await openCanvas({ canvasItems: { frame: FRAME, note: NOTE } });
  await fireEvent.keyDown(focused('canvas-frame'), { key: 'ArrowRight' });
  await waitFor(async () => {
    const { frame, note } = (await stored()).items;
    const step = (frame?.x ?? 0) - FRAME.x;
    expect(step).toBeGreaterThan(0);
    expect(note).toMatchObject({ x: NOTE.x + step, y: NOTE.y });
  });
});

it('lays the elements out as one step, which is undone and done again', async () => {
  const { workspace, stored } = await openCanvas({ canvasItems: { frame: FRAME, note: NOTE } });
  const before = await stored();
  await fireEvent.click(screen.getByTestId('canvas-layout'));
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Left to right' }));
  await vi.waitFor(async () => {
    expect(await stored()).not.toEqual(before);
  });
  await settle();
  const after = await stored();
  expect(Object.keys(after.places)).toHaveLength(3);
  expect(after.items.frame?.width).not.toBe(FRAME.width);
  await workspace.undoLast();
  expect(await stored()).toEqual(before);
  await workspace.redoLast();
  expect(await stored()).toEqual(after);
});

it('moves the plane with the keys where nothing is selected', async () => {
  await openCanvas();
  const surface = focused('canvas-surface');
  const plane = () => surface.style.backgroundPosition.split(' ').map(Number.parseFloat);
  const [x = 0, y = 0] = plane();
  await fireEvent.keyDown(surface, { key: 'ArrowRight' });
  await fireEvent.keyDown(surface, { key: 'ArrowUp', shiftKey: true });
  expect(plane()).toEqual([x - 60, y + 240]);
});

it('gives a reader who may not change the board nothing to change it with', async () => {
  const { board, workspace } = await openFirstBoard();
  const view = board.views[0];
  if (!view) throw new Error('no view');
  vi.spyOn(board, 'canEdit', 'get').mockReturnValue(false);
  const fields = { ...view.fields, viewType: 'canvas', canvasItems: { note: NOTE } };
  const onOpenCard = vi.fn();
  render(CanvasView, {
    props: { board, view: { ...view, fields } as BoardView, cards: board.cards, onOpenCard },
  });
  await fireEvent.keyDown(focused('canvas-sticky'), { key: 'Delete' });
  await fireEvent.keyDown(focused('canvas-sticky'), { key: ' ' });
  expect(screen.getByTestId('canvas-sticky').textContent).toContain('<b>x');
  for (const tool of ['canvas-add-sticky', 'canvas-import', 'canvas-selection']) {
    expect(screen.queryByTestId(tool)).toBeNull();
  }
  await fireEvent.keyDown(focused('canvas-card'), { key: 'Enter' });
  expect(onOpenCard).toHaveBeenCalledOnce();
  workspace.close();
});
