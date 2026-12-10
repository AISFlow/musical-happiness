/**
 * A JSON body over 64 KiB that the server did not read: it had no room for one
 * more such body (429, the reason `large_bodies_busy`), or the body came too
 * slowly (408, `request_too_slow`). Nothing was done either way (the contract's
 * "Answers"), and what the reader wrote is still theirs to save: such a request
 * is sent again by itself, after the wait the server asks for (about as long as
 * its room is held, minutes where bodies come slowly) or a wait that doubles,
 * for up to five minutes in all, while the save shows as under way. Only then is
 * it refused, told as one line that says the change is not saved yet and is
 * still where it was written (`Problems.svelte`); a save that could only take
 * its change back keeps it shown instead (`keepsWhatWasWritten`).
 */
import type { BackendError } from '../state/backend.ts';
import { keepsWhatWasWritten } from '../state/problems.ts';

/** The longest wait before one more try, in seconds: the most the server asks for. */
const LONGEST_WAIT_SECONDS = 60;

/** The first wait the tries double from, in seconds, where the server asks for less. */
const FIRST_WAIT_SECONDS = 2;

/** How long a request is sent again for, in all, before it is refused: five minutes. */
export const RESEND_FOR_MS = 5 * 60 * 1000;

/**
 * How long to wait before sending a refused request once more, in
 * milliseconds, after `tries` tries that waited `waited` in all: `undefined`
 * for a refusal that is no large body's, or once five minutes have been waited.
 */
export function largeBodyWait(
  error: BackendError,
  tries: number,
  waited: number,
): number | undefined {
  if (!keepsWhatWasWritten(error)) return undefined;
  const doubled = FIRST_WAIT_SECONDS * 2 ** tries;
  const asked = error.status === 429 ? (error.retryAfter ?? 1) : 0;
  const wait = Math.min(Math.max(asked, doubled, 1), LONGEST_WAIT_SECONDS) * 1000;
  return waited + wait > RESEND_FOR_MS ? undefined : wait;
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
