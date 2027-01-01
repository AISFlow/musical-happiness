/**
 * A canvas view as an editor uses it (lib/features/canvas/CanvasView.svelte),
 * on the backend in memory: what is added, written, joined, taken away and
 * undone is what the view stores; words are words, never markup; and a reader
 * finds nothing to change it with.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, onTestFinished, vi } from 'vitest';

import CanvasView from '$lib/features/canvas/CanvasView.svelte';
import { FirstTouch } from '$lib/features/canvas/first-touch.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { storedEdges, storedItems, type CanvasItem } from '$lib/logic/canvas-items.ts';

import { settle } from '../../state/support.ts';
import { openCanvasView } from './support.ts';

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
  Reflect.deleteProperty(document, 'elementFromPoint');
});

/** A canvas view of `fields`, drawn; `stored` is what it holds. */
async function openCanvas(fields: object = {}, canEdit = true) {
  const opened = await openCanvasView(fields);
  const { board, view } = opened;
  if (!canEdit) vi.spyOn(board, 'canEdit', 'get').mockReturnValue(false);
  const onOpenCard = vi.fn();
  const props = { board, view: view(), cards: board.cards, onOpenCard };
  const { rerender } = render(CanvasView, { props });
  const stored = async () => {
    await rerender({ view: view() });
    const { canvasItems, canvasEdges, canvasPositions: places = {} } = view().fields;
    return { items: storedItems(canvasItems), edges: storedEdges(canvasEdges), places };
  };
  return { ...opened, stored, onOpenCard };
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
  const { onOpenCard } = await openCanvas({ canvasItems: { note: NOTE } }, false);
  await fireEvent.keyDown(focused('canvas-sticky'), { key: 'Delete' });
  await fireEvent.keyDown(focused('canvas-sticky'), { key: ' ' });
  expect(screen.getByTestId('canvas-sticky').textContent).toContain('<b>x');
  for (const tool of ['canvas-add-sticky', 'canvas-import', 'canvas-selection']) {
    expect(screen.queryByTestId(tool)).toBeNull();
  }
  await fireEvent.keyDown(focused('canvas-card'), { key: 'Enter' });
  expect(onOpenCard).toHaveBeenCalledOnce();
});

/** Three notes in a row, far from the cards. */
const PLACES = { a: 9000, b: 9400, c: 9800 };
const Y = 80;

const all = (selector: string) => [...document.querySelectorAll(selector)];
const handle = (id: string, side: string) =>
  all(`.svelte-flow__node[data-id="${id}"] .svelte-flow__handle[data-handleid=${side}]`)[0] ??
  window;

/** Presses the right side of `from`, moves to the left side of `to` where given: not let go of. */
async function drag(from: keyof typeof PLACES, to?: keyof typeof PLACES) {
  const at = { clientX: PLACES[from] + 200, clientY: Y, button: 0 };
  const press = { ...at, pointerId: 1, isPrimary: true, bubbles: true };
  handle(from, 'right').dispatchEvent(new PointerEvent('pointerdown', press));
  await fireEvent.mouseDown(handle(from, 'right'), at);
  const end = { clientX: to === undefined ? 0 : PLACES[to], clientY: Y };
  if (to !== undefined) await fireEvent.mouseMove(document, end);
  return end;
}
const tell = (type: string, pointerId: number) =>
  fireEvent(window, new PointerEvent(type, { pointerId }));
const cancel = (pointerId: number) => tell('pointercancel', pointerId);
const pressOn = (target: EventTarget, how: PointerEventInit = {}) =>
  target.dispatchEvent(
    new PointerEvent('pointerdown', { pointerId: 1, isPrimary: true, bubbles: true, ...how }),
  );

/** Notes at `PLACES`. */
const notesInARow = () => {
  const note = { kind: 'sticky', y: 0, width: 200, height: 2 * Y, text: '' };
  return Object.fromEntries(Object.entries(PLACES).map(([id, x]) => [id, { ...note, x }]));
};

it.each([
  ['over the handle it was led to', 'b', undefined],
  ['with another finger on a handle', 'b', 'c'],
  ['before it moved', undefined, undefined],
] as const)('leaves nothing of an arrow cut short %s', async (_, reached, pressed) => {
  const { stored } = await openCanvas({ canvasItems: notesInARow() });
  const [pane = document.body] = all('.svelte-flow__pane');
  let over = pane;
  document.elementFromPoint = () => over;
  const edges = async () =>
    Object.values((await stored()).edges).map(({ from, to }) => `${from} ${to}`);
  const drawn = () => [all('.svelte-flow__connection').length, all('.svelte-flow__edge').length];

  if (pressed) await drag(pressed);
  await drag('a', reached);
  // Another pointer's end is not this one's.
  await cancel(2);
  expect(drawn()).toEqual([reached ? 1 : 0, 0]);
  await cancel(1);
  await fireEvent.mouseMove(document, { clientX: 9500, clientY: 300 });
  expect([...drawn(), ...(await edges())]).toEqual([0, 0]);

  // Let go over another canvas, as one come in the place of this.
  over = pane.cloneNode() as Element;
  await fireEvent.mouseUp(document, await drag('a', 'b'));
  over = pane;
  await fireEvent.mouseUp(document, await drag('b', 'c'));
  await vi.waitFor(async () => {
    expect(await edges()).toEqual(['b c']);
  });
  expect(drawn()).toEqual([0, 1]);
});

it('ends no arrow when a pointer that only clicked a handle is cancelled later', async () => {
  await openCanvas({ canvasItems: notesInARow() });
  const released = vi.fn();
  document.addEventListener('touchend', released);
  onTestFinished(() => {
    document.removeEventListener('touchend', released);
  });
  pressOn(handle('a', 'right'));
  await tell('pointerup', 1);
  await cancel(1);
  expect(released).not.toHaveBeenCalled();
  // Still down as another is lifted: the arrow it may have begun is ended.
  pressOn(handle('a', 'right'));
  await tell('pointerup', 2);
  await cancel(1);
  expect(released).toHaveBeenCalledOnce();
});

it.each([
  ['led to another handle', true],
  ['not moved yet', false],
])(
  'leaves nothing of a finger on a handle with Shift, %s, the system took over',
  async (_, led) => {
    const { stored } = await openCanvas({ canvasItems: notesInARow() });
    const [pane = document.body] = all('.svelte-flow__pane');
    const from = handle('a', 'right') as Element;
    // Svelte Flow's rectangle holds the finger, which is down for it.
    from.setPointerCapture = () => undefined;
    document.elementFromPoint = () => pane;
    const ended = vi.fn();
    document.addEventListener('touchend', ended);
    onTestFinished(() => {
      document.removeEventListener('touchend', ended);
    });
    // Once over, a rectangle leaves a frame of the same class around what it selected.
    const rectangles = () =>
      all('.svelte-flow__selection').filter(
        (one) => !one.closest('.svelte-flow__selection-wrapper'),
      );
    const drawn = () => [all('.svelte-flow__connection').length, rectangles().length];
    const at = (clientX: number) => ({ clientX, clientY: Y });
    const touch = (clientX: number) => ({ touches: [at(clientX)], changedTouches: [at(clientX)] });
    const finger = { pointerId: 1, isPrimary: true, pointerType: 'touch', bubbles: true };

    // Svelte Flow begins both with it: a rectangle, as Shift is held, and an arrow.
    await fireEvent.keyDown(document.body, { key: 'Shift', shiftKey: true });
    pressOn(from, { ...finger, ...at(PLACES.a + 200), shiftKey: true });
    await fireEvent.touchStart(from, touch(PLACES.a + 200));
    if (led) {
      await fireEvent(pane, new PointerEvent('pointermove', { ...finger, ...at(PLACES.b) }));
      await fireEvent.touchMove(from, touch(PLACES.b));
    }
    expect(drawn()).toEqual(led ? [1, 1] : [0, 0]);

    await fireEvent(from, new PointerEvent('pointercancel', finger));
    expect([...drawn(), ended.mock.calls.length]).toEqual([0, 0, 1]);
    await fireEvent.keyUp(document.body, { key: 'Shift' });
    // The next pointer goes over the plane and leaves it: neither goes on with it.
    const next = { pointerId: 2, isPrimary: true, bubbles: true };
    await fireEvent(pane, new PointerEvent('pointermove', { ...next, ...at(PLACES.c) }));
    await fireEvent.mouseMove(document, at(PLACES.c));
    expect(drawn()).toEqual([0, 0]);
    document.elementFromPoint = () => handle('c', 'left') as Element;
    await fireEvent.mouseUp(document, at(PLACES.c));
    expect([(await stored()).edges, ended.mock.calls.length]).toEqual([{}, 1]);
  },
);

it.each([
  ['is lifted', () => tell('pointerup', 1)],
  ['is cancelled', () => cancel(1)],
  [
    'is cancelled once the canvas is gone',
    () => {
      cleanup();
      return cancel(1);
    },
  ],
  ['presses elsewhere', () => pressOn(screen.getByTestId('canvas-surface'))],
] as const)('hears no more of a pressed handle once its pointer %s', async (_, end) => {
  await openCanvas({ canvasItems: notesInARow() });
  const add = vi.spyOn(window, 'addEventListener');
  const remove = vi.spyOn(window, 'removeEventListener');
  onTestFinished(() => {
    add.mockRestore();
    remove.mockRestore();
  });
  pressOn(handle('a', 'right'), { shiftKey: true });
  const heard = add.mock.calls.filter(([type]) => /^pointer(up|cancel)$/.test(type));
  expect(heard).toHaveLength(2);
  remove.mockClear();
  await end();
  // With what each was added with: one heard first and one heard last are two listeners.
  expect(remove.mock.calls).toEqual(expect.arrayContaining(heard));
});

it.each([
  ['goes on without a pointer the browser says is gone', new DOMException('', 'NotFoundError')],
  ['hides no other failure to hold the pointer', new TypeError('broken')],
])('a finger set down on a painted element %s', (_, error) => {
  const canvas = document.body.appendChild(document.createElement('div'));
  const made = canvas.appendChild(document.createElement('div'));
  made.className = 'svelte-flow__node';
  made.dataset.id = 'note';
  const capture = vi.fn(() => {
    throw error;
  });
  made.setPointerCapture = capture;
  document.elementFromPoint = () => made;
  const pressed = vi.fn();
  made.addEventListener('pointerdown', pressed);
  const event = new PointerEvent('pointerdown', { pointerType: 'touch', pointerId: 7 });
  onTestFinished(() => {
    canvas.remove();
  });
  canvas.dispatchEvent(event);
  const down = () => {
    new FirstTouch().down(event);
  };
  if (error instanceof DOMException) expect(down).not.toThrow();
  else expect(down).toThrow(error);
  expect(pressed).toHaveBeenCalledOnce();
  expect(capture).toHaveBeenCalledExactlyOnceWith(7);
});
