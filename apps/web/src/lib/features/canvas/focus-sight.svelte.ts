/**
 * Keeps the element of a canvas that has the focus in sight. The surface itself never
 * scrolls: the plane moves. Where the browser scrolled it to bring an element into sight (Tab
 * moved the focus there), that becomes a move of the plane and the surface goes back, so that
 * what is drawn from the viewport stays where it is shown.
 */
import { panBy } from '$lib/logic/viewport.ts';

import { inSight } from './canvas.ts';
import type { Screen } from './canvas-window.svelte.ts';

/** The name of the element or the arrow `target` is of. */
export function idOf(target: EventTarget | null): string | undefined {
  if (!(target instanceof Element)) return undefined;
  const of = target.closest('.svelte-flow__node, .svelte-flow__edge');
  return of?.getAttribute('data-id') ?? undefined;
}

export interface FocusSource extends Screen {
  /** Whether the plane is shown to others, and its place nobody's way of looking. */
  readonly shownToOthers: () => boolean;
}

export class FocusSight {
  readonly #source: FocusSource;
  /** The element or the arrow that had the focus last. */
  last = $state<string>();
  /** The frame in which an element the keys focused is brought into sight. */
  #frame: number | undefined;

  constructor(source: FocusSource) {
    this.#source = source;
  }

  readonly unscroll = (surface: HTMLElement): void => {
    const { scrollLeft, scrollTop } = surface;
    if (scrollLeft === 0 && scrollTop === 0) return;
    surface.scrollLeft = 0;
    surface.scrollTop = 0;
    const { whiteboard, viewport, shownToOthers } = this.#source;
    whiteboard.canvas.look(panBy(viewport(), -scrollLeft, -scrollTop), !shownToOthers());
  };

  /**
   * An element the keys focus is brought into sight once the browser has done what it does: it
   * scrolls the surface only where it can, towards the right and the bottom. One the pointer
   * pressed is left where it is: it may be about to be dragged.
   */
  readonly onfocusin = (event: FocusEvent & { currentTarget: HTMLElement }): void => {
    const { target, currentTarget: surface } = event;
    const id = idOf(target);
    if (!id || !(target instanceof Element)) return;
    this.last = id;
    if (!target.matches(':focus-visible')) return;
    this.close();
    this.#frame = requestAnimationFrame(() => {
      this.#frame = undefined;
      this.unscroll(surface);
      const { whiteboard, viewport, width, height } = this.#source;
      const [shown, box] = [viewport(), whiteboard.boxes.get(id)];
      const next = box && inSight(shown, box, width(), height());
      if (next && next !== shown) whiteboard.canvas.look(next);
    });
  };

  close(): void {
    if (this.#frame !== undefined) cancelAnimationFrame(this.#frame);
  }
}
