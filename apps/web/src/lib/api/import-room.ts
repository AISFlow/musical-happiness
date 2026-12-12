/**
 * An import the server had no room for: it runs only so many at once, and refuses one
 * more with 429, the reason `server_imports_busy` and `Retry-After` (the contract's
 * problem of that reason). Nothing was done, and an upload the import names stays to
 * be named again. So the request is sent again after the wait, twice as long each
 * time but never shorter than the server asks, while the screen goes on showing it
 * under way. The waits end `GIVE_UP_AFTER_MS` after the first refusal: a refusal whose
 * wait would end past that, or one waited out past it (the device slept through it),
 * reaches the screen, which says it in its own words (`state/import-problem.ts`,
 * `Problems.svelte`). A request that carries a file's bytes is never sent again: only
 * a commit that names an upload is, not the bytes it would send once more.
 */
import type { BackendError } from '../state/backend.ts';

import { waitToResend } from './large-bodies.ts';

/** The reason of the refusal. */
const SERVER_IMPORTS_BUSY = 'server_imports_busy';

/** The first wait when the server names none, in seconds. */
const FIRST_WAIT_SECONDS = 10;

/** The longest one wait the doubling grows to, in seconds; the server may ask for longer. */
const LONGEST_WAIT_SECONDS = 60;

/** How long after the first refusal a request is still sent again, in milliseconds. */
const GIVE_UP_AFTER_MS = 3 * 60_000;

/**
 * Milliseconds that only go forward, also while the device sleeps: `performance.now()`
 * stops on some systems while they sleep, and the wall clock can be set back, so the
 * further of the two since the start.
 */
function sinceStart(): () => number {
  const monotonic = performance.now();
  const wall = Date.now();
  return () => Math.max(performance.now() - monotonic, Date.now() - wall);
}

/** The waits of one request for the server's room for an import. */
export class ImportRoom {
  readonly #resends: boolean;
  #refused = 0;
  #elapsed: (() => number) | undefined;

  /** `resends`: whether the request may be sent again at all (it carries no file's bytes). */
  constructor(resends: boolean) {
    this.#resends = resends;
  }

  /**
   * The wait before the request is sent again after this refusal, in milliseconds:
   * `undefined` for a refusal that is not the server's lack of room for an import, and
   * once the wait would end past `GIVE_UP_AFTER_MS` after the first refusal.
   */
  next(error: BackendError): number | undefined {
    if (!this.#resends || error.status !== 429 || error.reason !== SERVER_IMPORTS_BUSY) {
      return undefined;
    }
    this.#elapsed ??= sinceStart();
    const asked = Math.max(error.retryAfter ?? FIRST_WAIT_SECONDS, 1) * 1000;
    const wait = Math.max(asked, Math.min(asked * 2 ** this.#refused, LONGEST_WAIT_SECONDS * 1000));
    if (this.#elapsed() + wait > GIVE_UP_AFTER_MS) return undefined;
    this.#refused += 1;
    return wait;
  }

  /**
   * Waits out this refusal, then resolves `true` for the request to be sent again, or
   * `false` at once for one not to wait out. Rejects with the refusal when the time
   * is up by the end of the wait, and with the signal's reason when it is given up.
   * `waiting` is told as the wait begins.
   */
  async resendAfter(
    error: BackendError,
    signal?: AbortSignal,
    waiting?: () => void,
  ): Promise<boolean> {
    const wait = this.next(error);
    if (wait === undefined) return false;
    waiting?.();
    await waitToResend(wait, signal);
    if ((this.#elapsed?.() ?? 0) > GIVE_UP_AFTER_MS) throw error;
    return true;
  }
}
