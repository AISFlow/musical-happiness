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
  /** The pointer that draws it. */
  #by: number | undefined;

  constructor(whiteboard: Whiteboard, viewport: () => Viewport) {
    this.#whiteboard = whiteboard;
    this.#viewport = viewport;
  }

  get drawn(): boolean {
    return this.#to !== undefined;
  }

  pressed(at: Point): void {
    // One whose end was never told is over by now.
    this.end();
    this.#from = at;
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
   * The system took the pointer over. Svelte Flow 2.1 goes on with its rectangle then: it is
   * told of the release it waits for, and of the click after it, or it would swallow the next.
   */
  cancel({ pointerId, target }: PointerEvent): void {
    if (!this.drawn || pointerId !== this.#by) return;
    for (const type of ['pointerup', 'click']) {
      target?.dispatchEvent(new PointerEvent(type, { pointerId, button: 0, bubbles: true }));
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
