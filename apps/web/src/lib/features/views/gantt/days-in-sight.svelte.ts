/**
 * Which days of a Gantt chart are in sight: where its box is scrolled to and how
 * wide its days are, which the page alone knows, read again as either changes.
 */
import { untrack } from 'svelte';
import { on } from 'svelte/events';

import type { Days } from '$lib/logic/dependencies.ts';
import type { Axis } from '$lib/logic/gantt.ts';
import { daysInSight } from '$lib/logic/view-schedule.ts';

export interface SightSource {
  axis: () => Axis;
  /** How wide the days in sight are, in pixels: the box less the column of titles. */
  room: () => number;
  /** The size of 1rem in pixels. */
  rem: () => number;
}

export class DaysInSight {
  readonly #source: SightSource;
  /** In rem, as the axis is. */
  #box = $state.raw({ left: 0, room: 0 });

  constructor(source: SightSource) {
    this.#source = source;
  }

  /** The days last worked out. Not reactive. */
  #last: Days | undefined;

  /**
   * The first and the last of them; undefined before the box is drawn. The same object while
   * they are the same days: most scrolls move no day in or out, and nothing is said anew then.
   */
  readonly days = $derived.by<Days | undefined>(() => {
    const next = daysInSight(this.#source.axis(), this.#box.left, this.#box.room);
    if (next?.first !== this.#last?.first || next?.last !== this.#last?.last) this.#last = next;
    return this.#last;
  });

  /** Follows the box that scrolls, and the column of titles that takes from its width. */
  attach(scroller: HTMLElement): () => void {
    const measure = (): void => {
      const rem = this.#source.rem();
      this.#box = { left: scroller.scrollLeft / rem, room: this.#source.room() / rem };
    };
    // Not followed: the attachment this is called from is what sets the box that `room` reads.
    untrack(measure);
    const stop = on(scroller, 'scroll', measure, { passive: true });
    const observer = new ResizeObserver(measure);
    observer.observe(scroller);
    const titles = scroller.querySelector('[data-gantt-corner]');
    if (titles) observer.observe(titles);
    return () => {
      stop();
      observer.disconnect();
    };
  }
}
