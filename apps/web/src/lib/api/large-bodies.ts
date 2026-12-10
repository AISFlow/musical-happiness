/**
 * A JSON body over 64 KiB that the server did not read: it had no room for one
 * more such body (429, the reason `large_bodies_busy`), or the body came too
 * slowly (408, `request_too_slow`). Nothing was done either way (the contract's
 * "Answers"), and what the reader wrote is still theirs to save. It is sent
 * again after the wait the server asks for (about as long as its room is held,
 * minutes where bodies come slowly) or a wait that doubles, for five minutes
 * from the refusal on a monotonic clock, the sends included, checked before
 * each send:
 *
 * - by its writer, where it keeps what was written (`KeptSaves`): a card's
 *   values, a day's text, a synced block's. Such a request is not sent again
 *   here (`RequestOptions.resends` false), so that a card's writes after it do
 *   not wait behind it;
 * - here (`Http`), for any other.
 *
 * A request sent again says whose it is (`ACCOUNT_HEADER`): the account it was
 * refused under. The server refuses it under another (412 `another_account`):
 * a write is never made under another account than the one it was written in.
 */
import { resendWait, RESEND_FOR_MS } from '../state/problems.ts';

/** The header a request sent again names the account it was written under by. */
export const ACCOUNT_HEADER = 'X-Fvoci-Account';

/**
 * The sends of one request again (`Http`): from its first refusal, on the
 * monotonic clock `now`, how long to wait before the next, or `undefined`
 * once five minutes would be past before it is sent.
 */
export class Resends {
  readonly #now: () => number;
  #since: number | undefined;
  #tries = 0;

  constructor(now: () => number = () => performance.now()) {
    this.#now = now;
  }

  /** The wait before the request is sent once more after `error`, if it is. */
  next(error: unknown): number | undefined {
    const now = this.#now();
    this.#since ??= now;
    const wait = resendWait(error, this.#tries);
    if (wait === undefined || now + wait - this.#since > RESEND_FOR_MS) return undefined;
    this.#tries += 1;
    return wait;
  }
}

/**
 * Waits `milliseconds` before the request is sent again. Rejects with the
 * signal's reason as soon as the request is given up meanwhile, as `fetch`
 * does.
 */
export function waitToResend(milliseconds: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const giveUp = (): void => {
      clearTimeout(timer);
      // The reason the caller gave, whatever it is: a string, an object, an error.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
      reject(signal?.reason);
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', giveUp);
      resolve();
    }, milliseconds);
    if (signal?.aborted) {
      giveUp();
      return;
    }
    signal?.addEventListener('abort', giveUp, { once: true });
  });
}
