/**
 * The window of a long table (table-window.ts) as the page keeps it: the
 * band of the content in sight, how high each row was when last drawn, and
 * the rows it must not stop drawing.
 *
 * The band moves only every half screen of scrolling (`bandFor`), so a
 * scroll does not draw the table anew on every frame. Each row drawn is
 * measured (../window-heights.ts); one that grows or shrinks
 * above what is in sight scrolls the table by as much, so nothing seems to
 * move, and no browser is let anchor the scroll as well (`overflow-anchor`).
 *
 * Besides those in sight, the rows near these are drawn: the row the focus
 * was in last (whose cell is the Tab stop, and whose menu, opened from its
 * focused button, may be open), the card opened last, and those the table
 * names (`pins`: the row being edited, the one a dragged row would land
 * before), and every row being dragged.
 */
import { tick, untrack } from 'svelte';
import type { Attachment } from 'svelte/attachments';

import { WindowHeights } from '../window-heights.ts';

import type { RowList } from './row-lists.ts';
import {
  bandFor,
  rowTops,
  tableLayout,
  WINDOW_FROM,
  type PlaceInput,
  type TableLayout,
  type WindowList,
} from './table-window.ts';

export interface WindowSource {
  /** The groups of rows as drawn. */
  lists(): readonly RowList[];
  /** Whether a group ends with a row that adds a card. */
  canAddTo(list: RowList): boolean;
  /** Whether a row that adds a card to no group follows the groups. */
  looseAdd(): boolean;
  /** The card opened now, if one is. */
  opened(): string | undefined;
  /** Other cards whose rows are drawn wherever they are. */
  pins(): readonly (string | undefined)[];
  /** The cards being dragged. */
  dragged(): readonly string[];
}

/** How high a row is taken to be until one is drawn: `min-h-9` and its line. */
const FIRST_GUESS = 37;

export class TableWindow {
  readonly #source: WindowSource;
  /** Increments when the scroller box resizes so drag clamping re-measures its left edge. */
  resized = $state(0);
  #band = $state.raw<{ from: number; to: number } | undefined>(undefined);
  /**
   * How high a row not drawn yet is taken to be: as the lowest row of a card
   * drawn so far. Most rows are as low as a row can be; one whose values
   * wrap is higher, and is measured once it is drawn. An object, replaced: rows measured
   * again are laid out at once then, though the lowest of them is as low as before.
   */
  #typical = $state.raw({ height: FIRST_GUESS });
  #sized = false;
  /** The card of the row that had the focus last. */
  #focusId = $state<string | undefined>(undefined);
  /**
   * The card opened last, read when the card is closed and the window drawn
   * anew for it: no state of its own, as KanbanColumn keeps it.
   */
  #openedLast: string | undefined;
  #scroller: HTMLElement | undefined;
  /** Where the reader is, as the last scroll told: a table drawn lower since may have cut that down. */
  #top = 0;
  /** The reader is scrolled to the very end. */
  #atEnd = false;
  // The scroll it makes for a row is followed by the scroll event that comes of it.
  readonly #heights = new WindowHeights(
    () => this.#typical.height,
    () => {
      this.#keepEnd();
    },
  );

  constructor(source: WindowSource) {
    this.#source = source;
  }

  /** How many rows of cards the table has. */
  readonly count = $derived.by(() =>
    this.#source.lists().reduce((total, list) => total + list.rows.length, 0),
  );
  /** The table draws only some of its rows. */
  readonly windowed = $derived(this.count > WINDOW_FROM);

  /**
   * Every row the keys move through, drawn or not, by its `data-row`, in
   * order: the heading, each group's heading, rows and row that adds a card,
   * the row that adds a card to no group, and the totals. The keys move by
   * it where the rows they lead to may not be drawn (grid-focus.ts).
   */
  readonly rowIds: readonly string[] = $derived.by(() => {
    const ids = ['header'];
    for (const list of this.#source.lists()) {
      if (list.group) ids.push(`group:${list.group.option.id}`);
      for (const row of list.rows) ids.push(row.card.id);
      if (!list.collapsed && this.#source.canAddTo(list)) ids.push(`add:${list.id}`);
    }
    if (this.#source.looseAdd()) ids.push('add:');
    ids.push('calculations');
    return ids;
  });

  /** The groups as the window knows them: another only when the rows are, not as they scroll. */
  readonly #lists: readonly WindowList[] = $derived.by(() =>
    this.#source.lists().map((list) => ({
      id: list.id,
      header: list.group !== undefined,
      rows: list.rows.map((row) => row.card.id),
      add: !list.collapsed && this.#source.canAddTo(list),
    })),
  );

  /** Where every row is: worked out again as the rows change and as one is measured anew. */
  readonly #places = $derived.by(() => {
    const measured = this.windowed ? this.#heights.reader() : undefined;
    const typical = this.#typical.height;
    const input: PlaceInput = {
      lists: this.#lists,
      height: measured ? (key) => measured(key) ?? typical : () => 0,
      top: typical,
    };
    return { input, tops: rowTops(input) };
  });

  readonly layout: TableLayout = $derived.by(() => {
    const windowed = this.windowed;
    const { from, to } = this.#band ?? bandFor(undefined, 0, 0);
    const opened = this.#source.opened();
    const { input, tops } = this.#places;
    return tableLayout(
      {
        ...input,
        looseAdd: this.#source.looseAdd(),
        windowed,
        from,
        to,
        pins: windowed ? [this.#focusId, opened ?? this.#openedLast, ...this.#source.pins()] : [],
        dragged: this.#source.dragged(),
      },
      tops,
    );
  });

  /**
   * Rows drawn at the end come in at their own height where the blank took
   * them to be another: the box shrinks or grows, a browser cuts the scroll
   * down to what is left, and the anchoring of the rows above would then
   * take the reader away from the end. A reader at the end stays there.
   */
  #keepEnd(): void {
    const scroller = this.#scroller;
    if (this.#atEnd && scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  /** Every card, and how far its row starts below the headings. */
  #starts(): { cardId: string; at: number }[] {
    const measured = this.#heights.reader();
    const height = (key: string): number => measured(key) ?? this.#typical.height;
    const starts: { cardId: string; at: number }[] = [];
    let at = 0;
    for (const list of this.#source.lists()) {
      if (list.group) at += height(`group:${list.id}`);
      for (const { card } of list.rows) {
        starts.push({ cardId: card.id, at });
        at += height(card.id);
      }
      if (!list.collapsed && this.#source.canAddTo(list)) at += height(`add:${list.id}`);
    }
    return starts;
  }

  #follow(scrollTop: number): void {
    this.#top = scrollTop;
    const band = bandFor(this.#band, scrollTop, this.#scroller?.clientHeight ?? 0);
    this.#heights.hold(band === this.#band ? undefined : scrollTop);
    this.#band = band;
  }

  /**
   * For `{@attach}` on the box that scrolls. It reads no state where it is
   * made: an attachment that did would be made anew whenever that changed,
   * and with it the observer of the rows' heights.
   */
  readonly attach: Attachment<HTMLElement> = (scroller) => {
    this.#scroller = scroller;
    const onScroll = (): void => {
      this.#atEnd = scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1;
      this.#follow(scroller.scrollTop);
    };
    const onFocusIn = (event: FocusEvent): void => {
      const row = event.target instanceof Element ? event.target.closest('[data-card]') : null;
      const cardId = row?.getAttribute('data-card');
      if (cardId) this.#focusId = cardId;
    };
    scroller.addEventListener('scroll', onScroll, { passive: true });
    scroller.addEventListener('focusin', onFocusIn);
    let resizeFrame: number | undefined;
    const scheduleResize = (): void => {
      if (typeof requestAnimationFrame === 'undefined') {
        onScroll();
        return;
      }
      if (resizeFrame !== undefined) return;
      resizeFrame = requestAnimationFrame(() => {
        resizeFrame = undefined;
        onScroll();
      });
    };
    // Defer resize-driven window changes to the next frame so mounting rows inside
    // the observed scroller never trips WebKit's ResizeObserver undelivered loop.
    const onResize = (): void => {
      this.resized += 1;
      scheduleResize();
    };
    const onWindowResize = (): void => {
      this.resized += 1;
    };
    const resized =
      typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(onResize);
    resized?.observe(scroller);
    window.addEventListener('resize', onWindowResize);
    const unwatch = this.#heights.watch(scroller);
    untrack(onScroll);
    return () => {
      if (resizeFrame !== undefined) cancelAnimationFrame(resizeFrame);
      resizeFrame = undefined;
      scroller.removeEventListener('scroll', onScroll);
      scroller.removeEventListener('focusin', onFocusIn);
      window.removeEventListener('resize', onWindowResize);
      resized?.disconnect();
      unwatch();
      this.#scroller = undefined;
    };
  };

  /** The card opened last stays drawn once it is closed. */
  keepOpened(cardId: string | undefined): void {
    if (cardId !== undefined) this.#openedLast = cardId;
  }

  /**
   * Draws the row of `cardId` where it is, as the row the focus is going to:
   * a key led to it, and it is focused once drawn.
   */
  reach(cardId: string): void {
    this.#focusId = cardId;
  }

  /**
   * Measures a row while it is drawn, by `key` as `height` in table-window.ts
   * names it; nothing while the table is drawn whole, or where nothing can
   * be measured. The rows of cards (whose keys are their ids) tell how high
   * one not drawn is taken to be; the headings of groups and the rows that
   * add a card are of other heights.
   */
  measure(key: string): Attachment<HTMLElement> | undefined {
    if (!this.windowed || typeof ResizeObserver === 'undefined') return undefined;
    const card = !key.includes(':');
    return (element) => {
      // Exactly, fractions too: as the rows drawn are measured.
      const height = element.getBoundingClientRect().height;
      untrack(() => {
        if (card && height > 0 && (!this.#sized || height < this.#typical.height)) {
          this.#sized = true;
          this.#typical = { height };
        }
      });
      return this.#heights.measure(element, key);
    };
  }

  /** Another view: every height is measured again. */
  reset(): void {
    this.#heights.clear();
    this.#sized = false;
  }

  /**
   * Other columns, or of other widths, were drawn, and the rows are as high as their values
   * now wrap: those drawn are measured at once, the others when they are drawn. The first row
   * that began in sight stays where it is, and a reader at the end stays there.
   */
  async reshape(): Promise<void> {
    const scroller = this.#scroller;
    if (!scroller || !this.windowed) {
      this.reset();
      return;
    }
    const [top, atEnd, before] = [this.#top, this.#atEnd, this.#starts()];
    // The headings stick to the top: a row that starts at `top` starts right under them, and one
    // less than a pixel above it was put there, by a scroll rounded to the pixels of the screen.
    const held = before.findIndex((row) => row.at > top - 1);
    const was = before[held]?.at ?? 0;
    const place = (): number => top + (this.#starts()[held]?.at ?? was) - was;
    this.#heights.remeasure();
    const measured = this.#heights.reader();
    const drawn = before.flatMap((row) => measured(row.cardId) ?? []);
    this.#typical = { height: drawn.length > 0 ? Math.min(...drawn) : this.#typical.height };
    this.#band = undefined;
    this.#follow(place());
    await tick();
    // A row drawn for this may be lower yet than `#typical`, and make those not drawn lower.
    this.#heights.measureDrawn();
    scroller.scrollTop = atEnd ? scroller.scrollHeight : place();
  }
}
