/**
 * The focus given back to an item when a drag ends.
 *
 * The page may draw the item a frame or more after the drop, not in the
 * update that takes the stand-in away, and a list may draw it anew a little
 * later still (moved out of the document and back, which takes the focus
 * with it). A single `focus()` then finds nothing to focus, or loses it again,
 * and the focus is left on the page: a keyboard user has to find the list
 * again. So for a few frames after the drop the item is given the focus
 * whenever the focus has fallen to the page, and left alone as soon as the
 * reader has put it anywhere else.
 */
import { tick } from 'svelte';

import { DRAG_SETTINGS } from './settings.ts';
import { CARRIED, ITEM, type SortableDom } from './sortable-dom.ts';

export class DropFocus {
  readonly #page: SortableDom;
  /** Counts the waits begun: one that is no longer the latest gives up. */
  #wait = 0;
  #frame: number | undefined;

  constructor(page: SortableDom) {
    this.#page = page;
  }

  /**
   * Gives the focus to the item, or to its handle: once the page has drawn
   * what the drop changed, and again on each of the next few frames that
   * find the focus fallen to the page.
   */
  async give(
    itemId: string,
    part: 'item' | 'handle' | undefined,
    preventScroll: boolean,
  ): Promise<void> {
    this.stop();
    const wait = this.#wait;
    await tick();
    let frames = 0;
    const look = (): void => {
      this.#frame = undefined;
      if (wait !== this.#wait || !this.#focus(itemId, part, preventScroll)) return;
      if (frames === DRAG_SETTINGS.dropFocusFrames) return;
      frames += 1;
      this.#frame = requestAnimationFrame(look);
    };
    look();
  }

  /** Gives up giving the focus: the lists are going away, or another drag begins. */
  stop(): void {
    this.#wait += 1;
    if (this.#frame !== undefined) cancelAnimationFrame(this.#frame);
    this.#frame = undefined;
  }

  /**
   * Focuses the item, or its handle, if it is drawn and the focus has fallen
   * to the page (or is still on the stand-in the drop takes away). Says
   * whether the focus is still the drop's to give: not once the reader has
   * put it somewhere else.
   */
  #focus(itemId: string, part: 'item' | 'handle' | undefined, preventScroll: boolean): boolean {
    const item = this.#page.first(ITEM, itemId);
    const target = item && part === 'handle' ? (this.#page.handlesOf(item)[0] ?? item) : item;
    const focused = document.activeElement;
    if (target !== undefined && focused === target) return true;
    const fallen =
      focused === null || focused === document.body || focused === this.#page.first(CARRIED);
    if (!fallen) return false;
    target?.focus({ preventScroll });
    return true;
  }
}
