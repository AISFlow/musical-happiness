/**
 * How high each row of a long table or gallery, or each card of a long
 * column of a board, was when it was last drawn, told by one ResizeObserver
 * over those drawn.
 *
 * A row that grows or shrinks above what is in sight moves what is in
 * sight: the box scrolls by as much at once, in the observer, so that
 * nothing seems to move. WebKit cuts a scroll down to a whole pixel, and the
 * rows' heights are not whole: what a scroll could not take is owed to the
 * next, so that the pixels lost do not add up. The window is told of the new heights a frame
 * later (`reader`): drawn in the observer, the rows it would add or take away would be
 * measured in the same pass, which a browser stops and reports as a loop
 * ("ResizeObserver loop completed with undelivered notifications"). For the
 * same reason `afterShift`, called in the observer, changes nothing the
 * window draws from: the window follows the box's scroll at its scroll event.
 * What changes no row drawn may follow a height at once (`readerNow`): the
 * room of the rows left out, the height of the whole, which, a frame behind,
 * would let a browser cut the scroll down to what they were.
 */
import { createSubscriber } from 'svelte/reactivity';

export class WindowHeights {
  readonly #measured = new Map<string, number>();
  readonly #keys = new Map<Element, string>();
  readonly #guess: (key: string) => number | undefined;
  readonly #afterShift: (() => void) | undefined;
  /** Tells whoever read `reader` in an effect, a frame after a row was measured anew. */
  readonly #subscribe: () => void;
  #update: (() => void) | undefined;
  /** Tells whoever read `readerNow` in an effect, as soon as a row was measured anew. */
  readonly #subscribeNow: () => void;
  #updateNow: (() => void) | undefined;
  #frame = 0;
  /** What the last scroll for a row could not take, less than a pixel. */
  #owed = 0;
  #observer: ResizeObserver | undefined;
  #box: HTMLElement | undefined;
  /** Where the reader was when the window last took other rows to draw (`hold`). */
  #held: number | undefined;

  /**
   * `guess`: how high a row not measured yet is taken to be, none to take it as high as it is
   * first measured; `afterShift`: after the box scrolled for a row.
   */
  constructor(guess: (key: string) => number | undefined, afterShift?: () => void) {
    this.#guess = guess;
    this.#afterShift = afterShift;
    this.#subscribe = createSubscriber((update) => {
      this.#update = update;
      return () => {
        this.#update = undefined;
      };
    });
    this.#subscribeNow = createSubscriber((update) => {
      this.#updateNow = update;
      return () => {
        this.#updateNow = undefined;
      };
    });
  }

  /**
   * How high each row was when last drawn, by its key. Read once where the
   * window is laid out, for all of its rows: whoever reads it in an effect
   * is told of new heights. (Each read in an effect follows the heights
   * anew, so a read for each row would follow them as many times.)
   */
  reader(): (key: string) => number | undefined {
    this.#subscribe();
    return (key) => this.#measured.get(key);
  }

  /**
   * The same, told at once, in the observer: for what changes no row drawn
   * (the room of those left out, the height of the whole), never for which
   * rows are drawn.
   */
  readerNow(): (key: string) => number | undefined {
    this.#subscribeNow();
    return (key) => this.#measured.get(key);
  }

  /** Forgets every height: the rows are of another shape. */
  clear(): void {
    this.#measured.clear();
    this.#changed();
    if (!this.#observer) return;
    for (const element of this.#keys.keys()) {
      this.#observer.unobserve(element);
      this.#observer.observe(element);
    }
  }

  /** Forgets every height but those of the rows drawn, which are measured now: they are of another shape. */
  remeasure(): void {
    this.#measured.clear();
    this.measureDrawn();
  }

  /** Measures the rows drawn now, for whom the observer would scroll the box a frame later. */
  measureDrawn(): void {
    for (const [element, key] of this.#keys) {
      const { height } = element.getBoundingClientRect();
      if (height > 0) this.#measured.set(key, height);
    }
    this.#changed();
  }

  /**
   * The window is about to draw other rows for a reader at `top`; none when it draws the
   * same. The blanks keep the whole as high as it was, so the reader stays where they
   * are. But WebKit lays the new rows out for the first time once those they replace are
   * gone, takes them to have no height in that pass, and cuts the scroll down to a whole
   * that much lower. The first of the new rows to be measured puts the reader back, in
   * the same turn, before anything is painted.
   */
  hold(top: number | undefined): void {
    this.#held = top;
  }

  #release(): void {
    const held = this.#held;
    this.#held = undefined;
    if (held === undefined || !this.#box) return;
    if (Math.abs(this.#box.scrollTop - held) >= 1) this.#box.scrollTop = held;
  }

  /** Follows the box the rows scroll in. */
  readonly watch = (box: HTMLElement): (() => void) => {
    this.#box = box;
    this.#owed = 0;
    return () => {
      this.#observer?.disconnect();
      this.#observer = undefined;
      this.#keys.clear();
      this.#box = undefined;
      if (this.#frame !== 0) cancelAnimationFrame(this.#frame);
      this.#frame = 0;
    };
  };

  /** Measures a row's box while it is drawn. */
  readonly measure = (element: HTMLElement, key: string): (() => void) => {
    this.#keys.set(element, key);
    this.#observer ??= new ResizeObserver(this.#onResized);
    // Force layout before observing so WebKit does not deliver an unlaid-out 0x0
    // entry on rAF-mounted items at minDepth and treat the subsequent
    // updateLayout() at the same depth as an undelivered notification loop.
    element.getBoundingClientRect();
    this.#observer.observe(element);
    this.#release();
    return () => {
      this.#keys.delete(element);
      this.#observer?.unobserve(element);
    };
  };

  readonly #onResized = (entries: readonly ResizeObserverEntry[]): void => {
    // Laid out and painted since: wherever the reader is now, they went there.
    this.#held = undefined;
    const top = this.#box?.scrollTop ?? 0;
    let shift = 0;
    let changed = false;
    for (const entry of entries) {
      const key = this.#keys.get(entry.target);
      const height = entry.borderBoxSize[0]?.blockSize ?? 0;
      if (key === undefined || height === 0) continue;
      const before = this.#measured.get(key) ?? this.#guess(key) ?? height;
      if (Math.abs(height - before) < 0.5 && this.#measured.has(key)) continue;
      this.#measured.set(key, height);
      changed = true;
      if (entry.target instanceof HTMLElement && entry.target.offsetTop < top) {
        shift += height - before;
      }
    }
    if (this.#box && shift !== 0) {
      this.#scrollBy(this.#box, shift);
      this.#afterShift?.();
    }
    if (changed) this.#changed();
  };

  #scrollBy(box: HTMLElement, shift: number): void {
    const wanted = box.scrollTop + shift + this.#owed;
    box.scrollTop = wanted;
    // Cut down to a whole pixel, the nearer whole pixel is better.
    if (box.scrollTop < wanted - 0.5) box.scrollTop = Math.round(wanted);
    const off = wanted - box.scrollTop;
    this.#owed = Math.abs(off) < 1 ? off : 0;
  }

  /** Tells `readerNow` of new heights at once, and the window in the next frame, once however many come in this one. */
  #changed(): void {
    this.#updateNow?.();
    if (typeof requestAnimationFrame === 'undefined') {
      this.#update?.();
      return;
    }
    if (this.#frame !== 0) return;
    this.#frame = requestAnimationFrame(() => {
      this.#frame = 0;
      this.#update?.();
    });
  }
}
