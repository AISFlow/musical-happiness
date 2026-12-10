/**
 * The saves the server did not read for room or pace (`keepsWhatWasWritten`)
 * after they were sent again for a while, kept where they were written until
 * they are saved: in memory only, never in the browser's storage (a diary's
 * text is among them). Each is its writer's to send again (`keep`); "Save
 * again" on the shell's line sends them all. While one is kept and what it
 * was written in is still there, leaving or reloading the page asks first
 * (`beforeunload`), so that it is not lost unsaid.
 */
export class KeptSaves {
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the writers' callbacks; `count` is what is drawn
  readonly #kept = new Map<string, Kept>();
  readonly #report: (error: unknown) => void;
  readonly #page: EventTarget | undefined;
  /** How many saves are kept. */
  count = $state(0);

  /** `report` tells a save sent again that failed; `page` asks before it is left. */
  constructor(report: (error: unknown) => void, page: EventTarget | undefined = globalThis.window) {
    this.#report = report;
    this.#page = page;
  }

  /**
   * Keeps the save of `key` until it is `saved`: `again` sends it once more,
   * and `there` says whether what it was written in is still there (a card,
   * a day's entry): one that is not is neither asked for nor sent.
   */
  keep(key: string, again: () => Promise<void>, there: () => boolean = () => true): void {
    this.#kept.set(key, { again, there });
    this.#counted();
  }

  /** The save of `key` was stored, or taken back as refused for another reason. */
  saved(key: string): void {
    if (this.#kept.delete(key)) this.#counted();
  }

  /** Sends every kept save once more; one the server does not read again is kept again. */
  async saveAgain(): Promise<void> {
    await Promise.all(
      [...this.#kept].map(async ([key, { again, there }]) => {
        if (!there()) {
          this.saved(key);
          return;
        }
        try {
          await again();
        } catch (error) {
          this.#report(error);
        }
      }),
    );
  }

  /** Whether leaving the page asks first now: a save is kept, and what it was written in is there. */
  get asks(): boolean {
    return [...this.#kept.values()].some(({ there }) => there());
  }

  readonly #asking = (event: Event): void => {
    if (this.asks) event.preventDefault();
  };

  #counted(): void {
    const asked = this.count > 0;
    this.count = this.#kept.size;
    if (!this.#page || asked === this.count > 0) return;
    if (this.count > 0) this.#page.addEventListener('beforeunload', this.#asking);
    else this.#page.removeEventListener('beforeunload', this.#asking);
  }
}

/** A kept save: how to send it again, and whether what it was written in is still there. */
interface Kept {
  again: () => Promise<void>;
  there: () => boolean;
}
