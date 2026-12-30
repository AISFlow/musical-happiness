/**
 * The rectangle drawn over a canvas to select what it touches. Svelte Flow draws it and
 * tells when it begins and ends; what is in it is asked of the whiteboard, which knows every
 * element, and Svelte Flow only those made (canvas-window.svelte.ts).
 */
import { untrack } from 'svelte';

import { toPlane, type Point, type Viewport } from '$lib/logic/viewport.ts';

import type { Whiteboard } from './whiteboard.svelte.ts';

export class SelectionArea {
  readonly #whiteboard: Whiteboard;
  readonly #viewport: () => Viewport;
  /** Where the pointer was pressed, on the plane: the plane may move under the rectangle. */
  #from: Point = { x: 0, y: 0 };
  /** Where the pointer is, on the screen, while the rectangle is drawn. */
  #to = $state.raw<Point | undefined>();
  /**
   * The pointer that draws it, from its press on: Svelte Flow keeps a rectangle of no size
   * from a press that may begin one, and draws it once the pointer has moved four pixels.
   */
  #by: number | undefined;

  constructor(whiteboard: Whiteboard, viewport: () => Viewport) {
    this.#whiteboard = whiteboard;
    this.#viewport = viewport;
  }

  get drawn(): boolean {
    return this.#to !== undefined;
  }

  /** A pointer is pressed at `at` of the plane; `by` names it where a rectangle may begin with it. */
  pressed(at: Point, by?: number): void {
    // One whose end was never told is over by now.
    this.end();
    this.#from = at;
    this.#by = by;
  }

  begin(to: Point, by: number): void {
    this.#to = to;
    this.#by = by;
  }

  move(to: Point, by: number): void {
    if (this.#to && by === this.#by) this.#to = to;
  }

  readonly end = (): void => {
    this.#to = undefined;
    this.#by = undefined;
  };

  /** A pointer is let go of: Svelte Flow does not tell the end where nothing may be selected any more. */
  release({ pointerId }: PointerEvent): void {
    if (pointerId === this.#by) this.end();
  }

  /**
   * The system took the pointer over. Svelte Flow 2.1 goes on with its rectangle then, and
   * with one not drawn yet at the next pointer that moves over the plane, pressed or not. It
   * is told of the release it waits for: of a drawn one with the click after it, or it would
   * swallow the next; of one not drawn from within the pane, where a release is no click
   * that takes the selection away.
   */
  cancel({ pointerId, target }: PointerEvent): void {
    if (pointerId !== this.#by) return;
    const pane = target instanceof Element ? target.closest('.svelte-flow__pane') : null;
    const [told, types] = this.drawn
      ? [target, ['pointerup', 'click']]
      : [pane?.firstElementChild, ['pointerup']];
    for (const type of types) {
      told?.dispatchEvent(new PointerEvent(type, { pointerId, button: 0, bubbles: true }));
    }
    this.end();
  }

  /** An effect of the canvas: selects as the pointer moves, and as the plane does at its edge. */
  readonly select = (): void => {
    if (!this.#to) return;
    const [from, to] = [this.#from, toPlane(this.#viewport(), this.#to)];
    const corner = { x: Math.min(from.x, to.x), y: Math.min(from.y, to.y) };
    const [width, height] = [Math.abs(from.x - to.x), Math.abs(from.y - to.y)];
    // What it selects is not what it follows: that would begin it again without an end.
    untrack(() => {
      this.#whiteboard.selectWithin({ ...corner, width, height });
    });
  };
}
