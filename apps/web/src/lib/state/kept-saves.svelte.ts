/**
 * The saves the server did not read (`keepsWhatWasWritten`), kept where they were
 * written until they are stored: in memory only, never in the browser's storage (a
 * diary's text is among them).
 *
 * - A kept save is sent again by itself, a new write each time, after a wait that
 *   doubles or the one the server asks for (`resendWait`), for five minutes from its
 *   refusal on a monotonic clock, the sends included, checked before each send.
 * - Each send goes out only while the page is signed in as the account it was refused
 *   under, and says so to the server, which refuses it under another (412
 *   `another_account`).
 * - Once the five minutes are over, or another account signed in, it is not sent by
 *   itself any more: the shell's line says it is not saved yet (`told`), with "Save
 *   again". What it was written in shows a mark with the same while it is kept
 *   (`keys`): dismissing the line does not take the way to save it.
 * - While one is kept and what it was written in is still there, leaving the page asks
 *   first (`beforeunload`): from its refusal until the server has stored it.
 */
import { SvelteSet } from 'svelte/reactivity';

import { anotherAccount, resendWait, RESEND_FOR_MS } from './problems.ts';

/** How a writer sends what it kept, and whether what it was written in is still there. */
export interface Keeper {
  /** Sends what is kept once more, as `account`, the one it was written under. */
  again: (account: string | undefined) => Promise<void>;
  /** Whether what it was written in is still there (a card, a day's entry). */
  there: () => boolean;
}

interface Kept extends Keeper {
  /** The account it was refused under. */
  account: string | undefined;
  /** When it was refused, on the monotonic clock. */
  since: number;
  tries: number;
  error: unknown;
  timer?: ReturnType<typeof setTimeout>;
  /** Not sent by itself any more: the line says it is not saved. */
  stopped: boolean;
  /** Being sent: a refusal now is of the send, not a new one. */
  sending: boolean;
  /** Kept again while being sent. */
  keptAgain: boolean;
}

export interface KeptSavesOptions {
  /** What asks before the page is left. */
  page?: EventTarget;
  /** The account the page is signed in as now. */
  account?: () => string | undefined;
  /** A monotonic clock, in milliseconds. */
  now?: () => number;
}

export class KeptSaves {
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the writers' callbacks; `keys` is what is drawn
  readonly #kept = new Map<string, Kept>();
  readonly #report: (error: unknown) => void;
  readonly #page: EventTarget | undefined;
  readonly #account: () => string | undefined;
  readonly #now: () => number;
  readonly #keys = new SvelteSet<string>();
  /** The refusal the shell's line tells of: a save no longer sent by itself. */
  told = $state.raw<unknown>(undefined);

  /** `report` tells a send that failed for another reason. */
  constructor(report: (error: unknown) => void, options: KeptSavesOptions = {}) {
    this.#report = report;
    this.#page = 'page' in options ? options.page : globalThis.window;
    this.#account = options.account ?? (() => undefined);
    this.#now = options.now ?? (() => performance.now());
  }

  /** The saves kept, by key: what their marks are drawn by. */
  get keys(): ReadonlySet<string> {
    return this.#keys;
  }

  /** How many saves are kept. */
  get count(): number {
    return this.#keys.size;
  }

  /**
   * Keeps the save of `key`, refused with `error`, until it is `saved`, and sends it
   * again by itself for a while. One kept again while it is sent keeps its first
   * refusal's time; a new refusal starts anew.
   */
  keep(key: string, keeper: Keeper, error: unknown): void {
    const earlier = this.#kept.get(key);
    clearTimeout(earlier?.timer);
    const kept: Kept = earlier?.sending
      ? { ...earlier, ...keeper, error, timer: undefined, keptAgain: true }
      : {
          ...keeper,
          account: earlier?.account ?? this.#account(),
          since: this.#now(),
          tries: 0,
          error,
          stopped: false,
          sending: false,
          keptAgain: false,
        };
    if (earlier?.sending) kept.tries += 1;
    this.#kept.set(key, kept);
    this.#counted();
    // Sent by itself again: the line goes, unless another save is no longer sent.
    if (earlier?.stopped) this.#untold();
    this.#next(key, kept);
  }

  /** The save of `key` was stored, or what it was written in is gone. */
  saved(key: string): void {
    const kept = this.#kept.get(key);
    if (!kept) return;
    clearTimeout(kept.timer);
    this.#kept.delete(key);
    this.#counted();
    this.#untold();
  }

  /** The line goes once no save it tells of is kept. */
  #untold(): void {
    if (![...this.#kept.values()].some((one) => one.stopped)) this.told = undefined;
  }

  /** Sends the kept saves once more, one after another, or only that of `key`: "Save again". */
  async saveAgain(key?: string): Promise<void> {
    this.told = undefined;
    for (const [one, kept] of [...this.#kept]) {
      if (key !== undefined && one !== key) continue;
      clearTimeout(kept.timer);
      Object.assign(kept, { since: this.#now(), tries: 0, stopped: false, timer: undefined });
      await this.#send(one);
    }
  }

  /** The line is dismissed; the marks stay while their saves are kept. */
  dismiss(): void {
    this.told = undefined;
  }

  /** Whether leaving the page asks first now: a save is kept, and what it was written in is there. */
  get asks(): boolean {
    return [...this.#kept.values()].some(({ there }) => there());
  }

  #next(key: string, kept: Kept): void {
    if (kept.sending || kept.stopped) return;
    const wait = anotherAccount(kept.error) ? undefined : resendWait(kept.error, kept.tries);
    if (wait === undefined || this.#now() + wait - kept.since > RESEND_FOR_MS) {
      this.#stop(kept);
      return;
    }
    kept.timer = setTimeout(() => {
      kept.timer = undefined;
      void this.#send(key);
    }, wait);
  }

  async #send(key: string): Promise<void> {
    const kept = this.#kept.get(key);
    if (!kept) return;
    if (!kept.there()) {
      this.saved(key);
      return;
    }
    // Checked before each send: the time since the refusal, and whose session it is.
    if (this.#now() - kept.since >= RESEND_FOR_MS || this.#account() !== kept.account) {
      this.#stop(kept);
      return;
    }
    Object.assign(kept, { sending: true, keptAgain: false });
    let failed = false;
    try {
      await kept.again(kept.account);
    } catch (error) {
      // Refused for another reason (too large alone, say): told, and kept, but not sent
      // by itself any more.
      this.#report(error);
      failed = true;
    }
    const now = this.#kept.get(key);
    if (!now) return;
    now.sending = false;
    if (failed) this.#stop(now);
    // Neither stored nor refused (what it waits for is under way): tried again later.
    else if (!now.keptAgain) now.tries += 1;
    this.#next(key, now);
  }

  #stop(kept: Kept): void {
    clearTimeout(kept.timer);
    kept.stopped = true;
    if (kept.there()) this.told = kept.error;
  }

  readonly #asking = (event: Event): void => {
    if (this.asks) event.preventDefault();
  };

  #counted(): void {
    const asked = this.#keys.size > 0;
    for (const key of [...this.#keys]) if (!this.#kept.has(key)) this.#keys.delete(key);
    for (const key of this.#kept.keys()) this.#keys.add(key);
    const asks = this.#keys.size > 0;
    if (!this.#page || asked === asks) return;
    if (asks) this.#page.addEventListener('beforeunload', this.#asking);
    else this.#page.removeEventListener('beforeunload', this.#asking);
  }
}
