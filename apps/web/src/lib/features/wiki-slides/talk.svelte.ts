/**
 * Where a talk is: its slides, of the page as the talk began, the one shown, what is open beside them, and
 * how long the speaker has talked. All of it is this reader's alone and ends
 * with the talk.
 */
import type { BodyNode } from '$lib/logic/body-nodes.ts';
import { buildWikiDeck, type SplitMode, type WikiSlide } from '$lib/logic/wiki-slides.ts';

export class Talk {
  readonly #title: string;
  readonly #body: BodyNode | null;
  /** What the speaker asked the page to be parted at; the page itself says until then. */
  #asked = $state<SplitMode | undefined>();
  #at = $state(0);
  readonly deck = $derived.by(() => buildWikiDeck(this.#title, this.#body, { mode: this.#asked }));
  readonly count = $derived(this.deck.slides.length);
  readonly at = $derived(Math.min(this.#at, this.count - 1));
  readonly slide = $derived(this.deck.slides[this.at]);
  notesOpen = $state(false);
  gridOpen = $state(false);

  constructor(title: string, body: BodyNode | null) {
    this.#title = title;
    this.#body = body;
  }

  readonly go = (to: number): void => {
    this.#at = Math.max(0, Math.min(to, this.count - 1));
  };

  readonly turn = (by: number): void => {
    this.go(this.at + by);
  };

  /** Parts the page otherwise, and stays at what is shown. */
  splitAt(mode: SplitMode): void {
    if (mode === this.deck.mode || (mode === 'rule' && !this.deck.divided)) return;
    const at = this.at;
    // A paragraph a note was cut from is made anew each time: another block tells the slide then.
    const shown = (this.slide?.body?.content ?? []).slice(0, 3);
    const holds = ({ body }: WikiSlide): boolean =>
      shown.some((block) => body?.content?.includes(block) ?? false);
    this.#asked = mode;
    // The first is the first either way.
    this.go(at === 0 ? 0 : Math.max(0, this.deck.slides.findIndex(holds)));
  }
}

const two = (value: number): string => String(value).padStart(2, '0');

/** How long the speaker has talked: started, paused and set back by hand. */
export class TalkTimer {
  /** What was counted before the last start, in milliseconds. */
  #before = $state(0);
  #since = $state<number | undefined>();
  #now = $state(0);
  readonly running = $derived(this.#since !== undefined);
  readonly #seconds = $derived(
    Math.floor(
      (this.#before + (this.#since === undefined ? 0 : Math.max(0, this.#now - this.#since))) /
        1000,
    ),
  );
  /** Minutes and seconds; a talk past an hour goes on counting its minutes. */
  readonly shown = $derived(`${two(Math.floor(this.#seconds / 60))}:${two(this.#seconds % 60)}`);

  readonly toggle = (): void => {
    const now = Date.now();
    if (this.#since === undefined) [this.#since, this.#now] = [now, now];
    else [this.#before, this.#since] = [this.#before + Math.max(0, now - this.#since), undefined];
  };

  readonly reset = (): void => {
    this.#before = 0;
    if (this.#since !== undefined) this.#since = this.#now = Date.now();
  };

  /** Reads the clock while it runs, and gives back what stops that; for an `$effect`. */
  readonly run = (): (() => void) | undefined => {
    if (!this.running) return undefined;
    const reading = setInterval(() => {
      this.#now = Date.now();
    }, 250);
    return () => {
      clearInterval(reading);
    };
  };
}
