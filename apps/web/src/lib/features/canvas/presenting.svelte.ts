/**
 * Showing the frames of a canvas to a room: full screen where the browser
 * has it, over the page where it has not or refuses (an iPhone's). The page
 * behind is out of reach meanwhile. What the plane was looked at from, and
 * where the focus was, come back at the end.
 */
import { tick } from 'svelte';

import type { Viewport } from '$lib/logic/viewport.ts';

import { CANVAS_ZOOM, SLIDE_ZOOM } from './canvas.ts';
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

  /** How far the plane may be zoomed: a slide as small as its frame is large. */
  get zoom() {
    return this.on ? SLIDE_ZOOM : CANVAS_ZOOM;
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

  /** Makes everything but `root` inert, as long as it covers the page; for `{@attach}`. */
  readonly cover = (root: HTMLElement): (() => void) => {
    const covered: Element[] = [];
    for (let at: Element = root; at !== document.body && at.parentElement; at = at.parentElement) {
      for (const beside of at.parentElement.children) {
        if (beside === at || beside.hasAttribute('inert')) continue;
        beside.setAttribute('inert', '');
        covered.push(beside);
      }
    }
    return () => {
      for (const one of covered) one.removeAttribute('inert');
    };
  };

  /** Full screen was entered or left: left by the browser's own keys, showing ends too. */
  readonly fullscreenChanged = (): void => {
    if (!document.fullscreenElement) this.end();
  };
}
