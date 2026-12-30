/**
 * The window of a long chart (chart-window.ts) as the page keeps it: how far
 * down the rows and across the days the box is scrolled, and the rows and
 * arrows that stay drawn wherever that is.
 *
 * Both bands move every half screen of scrolling (`bandFor`), so a scroll
 * draws nothing anew on most of its frames. On paper there is no scrolling:
 * a chart that is printed is drawn whole.
 */
import { flushSync, untrack } from 'svelte';
import { on } from 'svelte/events';

import { bandFor } from '../table/table-window.ts';

import type { ArrowLine } from './arrow-lines.ts';
import type { GanttChart } from './chart.svelte.ts';
import {
  arrowsNear,
  chartPieces,
  WINDOW_FROM,
  type Band,
  type ChartPiece,
} from './chart-window.ts';

export interface WindowSource {
  chart: () => Pick<GanttChart, 'arrows' | 'bars' | 'blocks' | 'lines'>;
  /** Cards whose rows are drawn wherever they are, besides the row the focus was in last. */
  pins: () => readonly (string | undefined)[];
  /** Arrows drawn wherever they are. */
  keptArrows: () => readonly (string | undefined)[];
  /** How wide the days in sight are, in pixels: the box less the column of titles. */
  room: () => number;
  /** The size of 1rem in pixels. */
  rem: () => number;
}

/** In rem: the height of a row (`--gantt-row`, Gantt.svelte) where no style sheet says it. */
const ROW_HEIGHT = 2.25;
/** In pixels: what is taken to be in sight where nothing is laid out. */
const SCREEN = 800;

export class ChartWindow {
  readonly #source: WindowSource;
  #down = $state.raw<Band>(bandFor(undefined, 0, SCREEN / 16 / ROW_HEIGHT));
  #across = $state.raw<Band>(bandFor(undefined, 0, SCREEN / 16));
  /** The card of the row the focus was in last: its bar, its title, its menu. */
  #focusId = $state<string | undefined>(undefined);
  #printing = $state(false);

  constructor(source: WindowSource) {
    this.#source = source;
  }

  /** The chart draws only some of its rows and arrows. */
  readonly windowed = $derived.by(
    () => !this.#printing && this.#source.chart().lines.length > WINDOW_FROM,
  );

  /** The list as drawn: blocks of rows, by their place in `GanttChart.blocks`, and blanks. */
  readonly pieces = $derived.by<ChartPiece[]>(() => {
    const { blocks, bars, lines } = this.#source.chart();
    if (!this.windowed) return blocks.map((_, at) => ({ kind: 'block', at }));
    const pins = [this.#focusId, ...this.#source.pins()];
    const rows = pins.map((id) => (id === undefined ? -1 : (bars.get(id)?.row ?? -1)));
    return chartPieces(lines.length, this.#down, rows);
  });

  readonly arrows = $derived.by<readonly ArrowLine[]>(() => {
    const { arrows, bars } = this.#source.chart();
    if (!this.windowed) return arrows;
    return arrowsNear(arrows, bars, this.#down, this.#across, this.#source.keptArrows());
  });

  /** Follows the box that scrolls, the column of titles that takes from its width, and the focus. */
  attach(scroller: HTMLElement): () => void {
    const follow = (): void => {
      const rem = this.#source.rem();
      const row = parseFloat(getComputedStyle(scroller).getPropertyValue('--gantt-row'));
      const height = (row || ROW_HEIGHT) * rem;
      const { scrollTop, scrollLeft, clientHeight } = scroller;
      this.#down = bandFor(this.#down, scrollTop / height, (clientHeight || SCREEN) / height);
      this.#across = bandFor(this.#across, scrollLeft / rem, (this.#source.room() || SCREEN) / rem);
    };
    // Not followed: the attachment this is called from is what sets the box that `room` reads.
    untrack(follow);
    const stop = on(scroller, 'scroll', follow, { passive: true });
    const stopFocus = on(scroller, 'focusin', (event) => {
      const row = event.target instanceof Element ? event.target.closest('[data-row]') : null;
      const cardId = row?.getAttribute('data-row');
      if (cardId) this.#focusId = cardId;
    });
    // The page is put on paper as it stands once the event is over.
    const print = (printing: boolean) => () => {
      flushSync(() => {
        this.#printing = printing;
      });
    };
    const stopPrint = [
      on(window, 'beforeprint', print(true)),
      on(window, 'afterprint', print(false)),
    ];
    // A frame later: rows drawn within the observer's own pass would trip WebKit's loop.
    let frame: number | undefined;
    const observer = new ResizeObserver(() => {
      frame ??= requestAnimationFrame(() => {
        frame = undefined;
        follow();
      });
    });
    observer.observe(scroller);
    const titles = scroller.querySelector('[data-gantt-corner]');
    if (titles) observer.observe(titles);
    return () => {
      stop();
      stopFocus();
      for (const each of stopPrint) each();
      observer.disconnect();
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }
}
