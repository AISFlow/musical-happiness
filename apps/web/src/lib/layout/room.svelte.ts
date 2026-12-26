/**
 * What a screen is laid out by. None of it is the User-Agent, and none of it
 * is a guess at the kind of device.
 *
 * - **Room.** How wide the box is that a part sits in. Two boxes are
 *   measured: `page`, the window less what the device keeps at its left and
 *   right edges, and `pane`, what is left of that for the board. The widths
 *   at which the layout changes are written once, in styles/app.css; classes
 *   use them as container queries, and this file reads the same variables
 *   for what a class cannot decide.
 * - **Pointer and hover** decide sizes and what may stay hidden, never the
 *   layout. In markup those are the `roomy:` and `can-hover:` variants.
 *
 * Nothing here is read once and kept. A box is measured whenever it changes
 * (a fold opens, the window is split, the device turns), and a width from
 * the style sheet is turned into pixels at the moment it is compared, so a
 * change of the reader's text size is followed too.
 */
import { MediaQuery } from 'svelte/reactivity';

/**
 * The three stages of a page. `compact`: a drawer, sheets, a card that fills
 * the screen. `medium`: a strip of the sidebar, popovers, a card that is a
 * panel at the side. `expanded`: a fixed sidebar, a card that is a dialog.
 */
export type Stage = 'compact' | 'medium' | 'expanded';

/** Reactive tick incremented when root `font-size` or `--container-*` tokens change. */
let rootVersion = $state.raw(0);
let observingRoot = false;

const px = (value: string): number => parseFloat(value) || 0;

/** A length the style sheet gives in rem, in pixels at the reader's text size. */
function boundary(name: string, fallbackRem = 0): number {
  const root = document.documentElement;
  if (!observingRoot && typeof MutationObserver !== 'undefined') {
    observingRoot = true;
    new MutationObserver(() => {
      rootVersion += 1;
    }).observe(root, { attributes: true, attributeFilter: ['style', 'class'] });
  }
  const style = getComputedStyle(root);
  const value = style.getPropertyValue(name).trim();
  const rem = value.endsWith('rem') ? parseFloat(value) : fallbackRem;
  return rootVersion >= 0 && rem > 0 ? rem * (px(style.fontSize) || 16) : 0;
}

const containerBoundary = (name: string, fallbackRem = 0): number =>
  boundary(`--container-${name}`, fallbackRem);

/** The size of the content of one element, kept up to date. */
export class Room {
  /** 0 until the element is on the page. */
  width = $state.raw(0);
  height = $state.raw(0);

  readonly #measured = $derived(this.width > 0);

  /** False while nothing was measured: nobody should act on a width of 0. */
  get measured(): boolean {
    return this.#measured;
  }

  /** Follows an element from now on. For `{@attach}`. */
  readonly attach = (element: HTMLElement): (() => void) => {
    const style = getComputedStyle(element);
    this.width = element.clientWidth - px(style.paddingLeft) - px(style.paddingRight);
    this.height = element.clientHeight - px(style.paddingTop) - px(style.paddingBottom);
    const observer = new ResizeObserver((entries) => {
      const entry = entries.at(-1);
      if (!entry) return;
      this.width = entry.contentRect.width;
      this.height = entry.contentRect.height;
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  };
}

/** The page: the window less the edges the device keeps. */
export class PageRoom extends Room {
  readonly #stage = $derived.by<Stage>(() => {
    if (!this.measured) return 'expanded';
    if (this.height > 0 && this.height < boundary('--stage-min-height')) return 'compact';
    if (this.width >= containerBoundary('expanded')) return 'expanded';
    return this.width >= containerBoundary('medium') ? 'medium' : 'compact';
  });

  readonly #wide = $derived(
    this.measured && this.stage === 'expanded' && this.width >= containerBoundary('wide', 90),
  );

  /**
   * The stage by width alone. A page too low for the wide layouts (a phone
   * on its side) is `compact` whatever its width.
   */
  get stage(): Stage {
    return this.#stage;
  }

  /**
   * Wide desktop surface (`>= --container-wide`, 90rem / 1440px) for 1920x1080
   * and 2560x1440 monitors; false before mount or outside `expanded` stage.
   */
  get wide(): boolean {
    return this.#wide;
  }
}

/** What the board has, once the sidebar has taken its part. */
export class PaneRoom extends Room {
  readonly #columns = $derived(this.width >= containerBoundary('columns'));
  readonly #header = $derived(this.width >= containerBoundary('header'));
  readonly #row = $derived(this.width >= containerBoundary('view-row'));
  readonly #expanded = $derived(this.width >= containerBoundary('expanded'));

  /** Two columns of a kanban fit side by side. */
  get columns(): boolean {
    return this.#columns;
  }
  /** A wide pane: wider columns of a kanban and a table. */
  get header(): boolean {
    return this.#header;
  }
  /** The header of a view fits in one row, with every tool. */
  get row(): boolean {
    return this.#row;
  }
  /** The top bar has room for a running timer beside its tools. */
  get expanded(): boolean {
    return this.#expanded;
  }
}

/** The room the device keeps at each edge, in pixels: for parts that are placed by script. */
class Insets {
  #safe = $state.raw<[number, number, number, number]>([0, 0, 0, 0]);
  /** The height the on-screen keyboard covers where the page was not shrunk for it. */
  keyboard = $state.raw(0);

  /** Starts reading safe-area insets and `1rem` text-size changes. */
  watch(): () => void {
    const probe = document.createElement('div');
    probe.style.cssText =
      'position:fixed;visibility:hidden;pointer-events:none;box-sizing:content-box;width:1rem;' +
      'padding:var(--safe-top) var(--safe-right) var(--safe-bottom) var(--safe-left)';
    document.body.append(probe);
    const refresh = (): void => {
      const style = getComputedStyle(probe);
      this.#safe = [
        px(style.paddingTop),
        px(style.paddingRight),
        px(style.paddingBottom),
        px(style.paddingLeft),
      ];
    };
    refresh();
    window.addEventListener('resize', refresh);
    let lastRem = 0;
    const remObserver =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver((entries) => {
            const width = entries.at(-1)?.contentRect.width;
            if (!width) return;
            if (lastRem && width !== lastRem) rootVersion += 1;
            lastRem = width;
          });
    remObserver?.observe(probe);
    return () => {
      remObserver?.disconnect();
      window.removeEventListener('resize', refresh);
      probe.remove();
    };
  }

  /** The distance a popover keeps from each edge of the screen. */
  get collisionPadding(): { top: number; right: number; bottom: number; left: number } {
    const [top, right, bottom, left] = this.#safe;
    return {
      top: 8 + top,
      right: 8 + right,
      // A popover next to a field stays above the keyboard that came up for it.
      bottom: 8 + bottom + this.keyboard,
      left: 8 + left,
    };
  }
}

/**
 * Whether the main pointer is a finger. For the one thing that is neither
 * layout nor size: a finger has not asked for the keyboard, so nothing that
 * opens under one puts the focus into a field.
 */
export const fingerPointer = new MediaQuery('(pointer: coarse)');

/** The page. The entry point attaches it to the element the app is mounted in. */
export const page = new PageRoom();

/** What the board has. The shell attaches it to the box the board is drawn in. */
export const pane = new PaneRoom();

export const insets = new Insets();
