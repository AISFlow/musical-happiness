/**
 * The saves the server did not read for room or pace (`keepsWhatWasWritten`)
 * after they were sent again for a while, kept where they were written until
 * they are saved: in memory only, never in the browser's storage (a diary's
 * text is among them). Each is its writer's to send again (`keep`); "Save
 * again" on the shell's line sends them all. While one is kept, leaving or
 * reloading the page asks first (`beforeunload`), so that it is not lost unsaid.
 */
export class KeptSaves {
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the writers' callbacks; `count` is what is drawn
  readonly #again = new Map<string, () => Promise<void>>();
  readonly #report: (error: unknown) => void;
  readonly #page: EventTarget | undefined;
  /** How many saves are kept. */
  count = $state(0);

  /** `report` tells a save sent again that failed; `page` asks before it is left. */
  constructor(report: (error: unknown) => void, page: EventTarget | undefined = globalThis.window) {
    this.#report = report;
    this.#page = page;
  }

  /** Keeps the save of `key` until it is `saved`: `again` sends it once more. */
  keep(key: string, again: () => Promise<void>): void {
    this.#again.set(key, again);
    this.#counted();
  }

  /** The save of `key` was stored, or taken back as refused for another reason. */
  saved(key: string): void {
    if (this.#again.delete(key)) this.#counted();
  }

  /** Sends every kept save once more; one the server does not read again is kept again. */
  async saveAgain(): Promise<void> {
    await Promise.all(
      [...this.#again.values()].map(async (again) => {
        try {
          await again();
        } catch (error) {
          this.#report(error);
        }
      }),
    );
  }

  readonly #asking = (event: Event): void => {
    event.preventDefault();
  };

  #counted(): void {
    const asked = this.count > 0;
    this.count = this.#again.size;
    if (!this.#page || asked === this.count > 0) return;
    if (this.count > 0) this.#page.addEventListener('beforeunload', this.#asking);
    else this.#page.removeEventListener('beforeunload', this.#asking);
  }
}
