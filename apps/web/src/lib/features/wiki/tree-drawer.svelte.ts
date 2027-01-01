/**
 * The tree of a wiki as a drawer over the page, in a narrow pane: modal while it is out, put
 * away by Escape, by "back" and by its buttons, the focus back on the button that opened it.
 *
 * It is out over the place it was opened over only: when the screen shows another (a page that
 * was deleted elsewhere, an address followed), the drawer is away, and stays away when that
 * place is back.
 */
import { tick } from 'svelte';

import { focusRevealed } from '$lib/focus.ts';
import { closeOnBack } from '$lib/layout/back.svelte.ts';
import { coverPane } from '$lib/layout/over-pane.svelte.ts';

/** The screen's: whether the tree is a drawer, and the wiki and page on it, as one key. */
interface Context {
  narrow: boolean;
  place: string;
}

// Away over every place: a function of the place only so that the derived, which is
// written when the drawer is asked out, is made anew (away) when the place changes.
const away = (_over: string): boolean => false;

/** The places of the drawer the Tab key stops at, in order. */
const stops = (within: HTMLElement): HTMLElement[] =>
  Array.from(
    within.querySelectorAll<HTMLElement>(
      'button:not([tabindex="-1"]):not(:disabled), a[href]:not([tabindex="-1"]), [tabindex="0"]',
    ),
  );

/** Made as its screen is: it follows the screen, and ends with it. */
export class TreeDrawer {
  readonly #context: () => Context;
  readonly #place = $derived.by(() => this.#context().place);
  #asked = $derived(away(this.#place));
  /** The drawer is over the page. */
  readonly out = $derived.by(() => this.#context().narrow && this.#asked);
  panel = $state.raw<HTMLElement>();
  /** The button that opens it. */
  opener = $state.raw<HTMLElement | null>(null);

  constructor(context: () => Context) {
    this.#context = context;
    coverPane(() => this.out);
    closeOnBack(
      () => this.out,
      () => {
        void this.close();
      },
    );
  }

  /** Opens the drawer with the focus on the tree's page in the tab order (none: its close button). */
  async open(): Promise<void> {
    this.#asked = true;
    await tick();
    const target =
      this.panel?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]') ??
      this.panel?.querySelector<HTMLElement>('button');
    focusRevealed(target);
  }

  /** Puts the drawer away, the focus back on the button that opened it once it is no longer inert. */
  async close(): Promise<void> {
    this.#asked = false;
    await tick();
    focusRevealed(this.opener);
  }

  /** Puts the drawer away for what takes the focus itself. */
  dismiss(): void {
    if (this.out) this.#asked = false;
  }

  onkeydown = (event: KeyboardEvent): void => {
    if (!this.out || event.defaultPrevented || !this.panel) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      void this.close();
    } else if (event.key === 'Tab') {
      // A modal drawer: Tab goes round inside it.
      const inside = stops(this.panel);
      const [first, last] = [inside[0], inside.at(-1)];
      const at = document.activeElement;
      if (!event.shiftKey && at === last) {
        event.preventDefault();
        first?.focus();
      } else if (event.shiftKey && at === first) {
        event.preventDefault();
        last?.focus();
      }
    }
  };
}
