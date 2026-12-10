/**
 * A JSON body over 64 KiB that the server had no room for: it reads only so many
 * such bodies at once, and refuses one more with 429 and the reason
 * `large_bodies_busy` (the contract's "Answers"). Nothing was done, and
 * `Retry-After` says when to send it again: about as long as the server's
 * permits are held, which is minutes where bodies come slowly.
 * So such a request is sent once more by itself after the wait, and a second
 * refusal is the request's, told as one (`Problems.svelte`).
 */
import type { BackendError } from '../state/backend.ts';

/** The reason of the refusal. */
export const LARGE_BODIES_BUSY = 'large_bodies_busy';

/**
 * The longest wait before the one more try, in seconds, whatever the server asks:
 * the most the server asks for.
 */
const LONGEST_WAIT_SECONDS = 60;

/**
 * How long to wait before sending a refused request once more, in milliseconds:
 * `undefined` for a refusal that is not the server's lack of room.
 */
export function largeBodyWait(error: BackendError): number | undefined {
  if (error.status !== 429 || error.reason !== LARGE_BODIES_BUSY) return undefined;
  const asked = error.retryAfter ?? 1;
  return Math.min(Math.max(asked, 1), LONGEST_WAIT_SECONDS) * 1000;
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
