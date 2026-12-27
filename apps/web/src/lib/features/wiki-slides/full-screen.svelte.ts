/**
 * The whole screen for a talk, where the browser gives it: an iPhone does
 * not, and a browser refuses it to a page that asks too long after a press.
 * The slides cover the page either way. The document itself is what is shown
 * full screen, so that what opens over the slides (a tooltip, a dialog of the
 * app) is seen there too.
 */
export class FullScreen {
  readonly offered = typeof document.documentElement.requestFullscreen === 'function';
  on = $state(false);
  /** The browser left it at a key of its own (Escape), which it tells no page. */
  readonly #left: () => void;
  /** It is being left from here. */
  #leaving = false;
  #ended = false;

  constructor(left: () => void) {
    this.#left = left;
  }

  readonly enter = (): void => {
    if (!this.offered) return;
    void document.documentElement.requestFullscreen().then(
      () => {
        // Granted after the talk was over.
        if (this.#ended) this.#leave();
      },
      // dropped: the slides are shown without it just the same
      () => undefined,
    );
  };

  readonly toggle = (): void => {
    if (this.on) this.#leave();
    else this.enter();
  };

  /** For `fullscreenchange`. */
  readonly changed = (): void => {
    const now = Boolean(document.fullscreenElement);
    const left = this.on && !now && !this.#leaving;
    this.on = now;
    this.#leaving = false;
    if (left) this.#left();
  };

  readonly end = (): void => {
    this.#ended = true;
    this.#leave();
  };

  #leave(): void {
    if (!document.fullscreenElement) return;
    this.#leaving = true;
    // dropped: the browser left it already
    void document.exitFullscreen().catch(() => undefined);
  }
}

/** Puts the page out of reach while `root`, a child of the document's body, covers it. */
export function coverPage(root: HTMLElement): () => void {
  const covered = [...document.body.children].filter(
    (beside) => !beside.contains(root) && !beside.hasAttribute('inert'),
  );
  for (const beside of covered) beside.setAttribute('inert', '');
  return () => {
    for (const beside of covered) beside.removeAttribute('inert');
  };
}
