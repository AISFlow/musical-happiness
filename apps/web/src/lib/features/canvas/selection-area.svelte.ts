/**
 * The rectangle drawn over a canvas to select what lies whole in it. Svelte Flow draws it and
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

  constructor(whiteboard: Whiteboard, viewport: () => Viewport) {
    this.#whiteboard = whiteboard;
    this.#viewport = viewport;
  }

  get drawn(): boolean {
    return this.#to !== undefined;
  }

  pressed(at: Point): void {
    this.#from = at;
  }

  begin(to: Point): void {
    this.#to = to;
  }

  move(to: Point): void {
    if (this.#to) this.#to = to;
  }

  readonly end = (): void => {
    this.#to = undefined;
  };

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
