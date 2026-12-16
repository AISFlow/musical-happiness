/**
 * Where the bubble over a selection stands (SelectionBubbleBar.svelte): over
 * what is chosen, its middle over the middle of it, never past an edge of
 * the window; under it where there is no room above inside the box that
 * scrolls the body, or where `below` asks (a touch screen puts its own menu
 * over a selection).
 *
 * The bubble is placed inside the editor's frame (`position: absolute`), not
 * against the window: the dialog of a card moves its content, and what is
 * fixed in it would be fixed to the dialog.
 */
import type { Editor } from '@tiptap/core';
import { NodeSelection } from '@tiptap/pm/state';

const GAP = 8;
const EDGE = 8;

/** The rectangle of what is chosen, in the window: an image's box, or the ends of the text. */
export function selectionRect(editor: Editor): DOMRect | undefined {
  const { view, state } = editor;
  const { selection } = state;
  if (selection instanceof NodeSelection) {
    const dom = view.nodeDOM(selection.from);
    return dom instanceof HTMLElement ? dom.getBoundingClientRect() : undefined;
  }
  try {
    const start = view.coordsAtPos(selection.from);
    const end = view.coordsAtPos(selection.to);
    // On two lines the ends are far apart: the whole width of the lines, then.
    const oneLine = Math.abs(start.top - end.top) < 2;
    const domRect = oneLine ? undefined : view.dom.getBoundingClientRect();
    const left = domRect ? domRect.left : Math.min(start.left, end.left);
    const right = domRect ? domRect.right : Math.max(start.right, end.right);
    return new DOMRect(left, start.top, right - left, end.bottom - start.top);
  } catch {
    // A position the view has not drawn (it is being made anew).
    return undefined;
  }
}

/** The box that scrolls `element` up and down; undefined where the window does. */
export function scrollingBox(element: HTMLElement): HTMLElement | undefined {
  for (let at = element.parentElement; at; at = at.parentElement) {
    const { overflowY } = getComputedStyle(at);
    if (overflowY === 'auto' || overflowY === 'scroll') return at;
  }
  return undefined;
}

/**
 * Puts the bubble next to `target`, a rectangle in the window, and inside the box that
 * scrolls the body as well as the window: that box cuts off what is past its sides (a
 * card's dialog), and a press there would land on what is under it.
 */
export function placeBubble(
  bubble: HTMLElement,
  target: DOMRect,
  below: boolean,
  cachedBox?: HTMLElement | null,
): void {
  const frame = bubble.offsetParent;
  if (!(frame instanceof HTMLElement)) return;
  // Batch all geometry reads before mutating styles; only update `maxWidth` when it actually
  // changed so steady-state scroll frames never force a synchronous reflow before reading size.
  const scroller = cachedBox === undefined ? scrollingBox(frame) : (cachedBox ?? undefined);
  const origin = frame.getBoundingClientRect();
  const box = scroller?.getBoundingClientRect();
  const page = bubble.ownerDocument.defaultView;
  const leftmost = Math.max(0, box?.left ?? 0) + EDGE;
  const rightmost = Math.min(page?.innerWidth ?? origin.right, box?.right ?? Infinity) - EDGE;
  const nextMaxWidth = `${String(Math.max(0, rightmost - leftmost))}px`;
  if (bubble.style.maxWidth !== nextMaxWidth) bubble.style.maxWidth = nextMaxWidth;
  const width = bubble.offsetWidth;
  const height = bubble.offsetHeight;
  const left = Math.max(
    leftmost,
    Math.min(target.left + target.width / 2 - width / 2, rightmost - width),
  );
  const above = target.top - GAP - height;
  const under = below || above < Math.max(EDGE, box?.top ?? 0);
  const top = under ? target.bottom + GAP : above;
  const nextLeft = `${String(left - origin.left)}px`;
  const nextTop = `${String(top - origin.top)}px`;
  const nextSide = under ? 'bottom' : 'top';
  if (bubble.style.left !== nextLeft) bubble.style.left = nextLeft;
  if (bubble.style.top !== nextTop) bubble.style.top = nextTop;
  if (bubble.dataset.side !== nextSide) bubble.dataset.side = nextSide;
}
