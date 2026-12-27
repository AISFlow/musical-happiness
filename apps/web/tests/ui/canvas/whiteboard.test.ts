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
  // Safari tells of a key that ends a composition by its code alone: the writing goes on.
  await fireEvent.keyDown(field, { key: 'Escape', keyCode: 229 });
  expect(field.isConnected).toBe(true);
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

it('says that the view took nothing of a file, and that a layout could not be made', async () => {
  const { workspace, backend } = await openCanvas();
  const report = vi.spyOn(workspace, 'report').mockImplementation(() => undefined);
  vi.doMock('$lib/features/canvas/auto-layout.ts', () => {
    throw new Error('the chunk is gone');
  });
  await fireEvent.click(screen.getByTestId('canvas-layout'));
  await fireEvent.click(await screen.findByRole('menuitem', { name: 'Left to right' }));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('load', expect.any(Error));
  });
  vi.doUnmock('$lib/features/canvas/auto-layout.ts');
  const made = { createdCardIds: ['c'], relations: 0, skippedNodes: 0, skippedEdges: 0 };
  if (!backend.knowledge) throw new Error('no knowledge');
  const bring = vi.spyOn(backend.knowledge, 'importCanvas');
  for (const placed of [false, true]) {
    bring.mockResolvedValueOnce({ ...made, placed });
    const files = [new File(['{}'], 'a.canvas')];
    await fireEvent.change(screen.getByTestId('canvas-import-file'), { target: { files } });
    await waitFor(() => {
      expect(screen.queryAllByText(/The canvas could not be changed/)).toHaveLength(placed ? 0 : 1);
    });
  }
});

it('keeps the keys in the bar while the frames are shown, and the page behind out of reach', async () => {
  await openCanvas({ canvasItems: { one: FRAME, two: { ...FRAME, title: 'Next', order: 1 } } });
  const behind = document.body.appendChild(document.createElement('button'));
  const canvas = screen.getByTestId('canvas');
  await fireEvent.click(screen.getByTestId('canvas-present'));
  const said = () => screen.getByTestId('canvas-slide').textContent;
  expect([canvas.role, canvas.ariaModal, behind.hasAttribute('inert')]).toEqual([
    'dialog',
    'true',
    true,
  ]);
  const press = (key: string, shiftKey = false) =>
    fireEvent.keyDown(document.activeElement ?? document.body, { key, shiftKey });
  const now = () => (document.activeElement as HTMLElement).dataset.testid;
  // The first of two is shown: there is no going back from it.
  const round = ['canvas-slide-next', 'canvas-slide-jump', 'canvas-present-end'];
  for (const stop of [...round, round[0]]) {
    await press('Tab');
    expect(now()).toBe(stop);
  }
  await press('Tab', true);
  expect(now()).toBe('canvas-present-end');
  // A key pressed in what opened over the slides is not theirs.
  await fireEvent.keyDown(behind, { key: 'ArrowRight' });
  expect(said()).toContain('Intro');
  await press('ArrowRight');
  expect(said()).toContain('Next');
  await press('Escape');
  await waitFor(() => {
    expect([canvas.role, behind.hasAttribute('inert')]).toEqual([null, false]);
  });
  behind.remove();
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
