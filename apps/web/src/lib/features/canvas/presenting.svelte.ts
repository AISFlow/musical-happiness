/**
 * Showing the frames of a canvas to a room: full screen where the browser
 * has it, over the page where it has not or refuses (an iPhone's). What the
 * plane was looked at from, and where the focus was, come back at the end.
 */
import { tick } from 'svelte';

import type { Viewport } from '$lib/logic/viewport.ts';

import type { CanvasState } from './canvas-state.svelte.ts';

export class Presenting {
  readonly #canvas: CanvasState;
  /** The element shown full screen. */
  readonly #root: () => HTMLElement | undefined;
  on = $state(false);
  #before: { look: Viewport | undefined; opener: Element | null } | undefined;

  constructor(canvas: CanvasState, root: () => HTMLElement | undefined) {
    this.#canvas = canvas;
    this.#root = root;
  }

  start(): void {
    this.#before = { look: this.#canvas.viewport, opener: document.activeElement };
    this.on = true;
    const root = this.#root();
    if (typeof root?.requestFullscreen !== 'function') return;
    // dropped: the frames are shown without full screen just the same
    void root.requestFullscreen().then(this.#leave, () => undefined);
  }

  /** Leaves full screen once nothing is shown: it may be granted after the end. */
  readonly #leave = (): void => {
    const root = this.#root();
    if (this.on || !root || document.fullscreenElement !== root) return;
    // dropped: the browser left it already
    void document.exitFullscreen().catch(() => undefined);
  };

  readonly end = (): void => {
    if (!this.on) return;
    this.on = false;
    this.#leave();
    const { look, opener } = this.#before ?? {};
    if (look) this.#canvas.look(look, false);
    void tick().then(() => {
      if (opener instanceof HTMLElement) opener.focus({ preventScroll: true });
    });
  };

  /** Full screen was entered or left: left by the browser's own keys, showing ends too. */
  readonly fullscreenChanged = (): void => {
    if (!document.fullscreenElement) this.end();
  };
}
