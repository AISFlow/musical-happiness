/**
 * An import the server had no room for: it runs only so many at once, and refuses one
 * more with 429, the reason `server_imports_busy` and `Retry-After` (the contract's
 * problem of that reason). Nothing was done, and an upload the import names stays to
 * be named again. So the request is sent again after the wait, twice as long each
 * time, while the screen goes on showing it under way; only a refusal that lasts past
 * `GIVE_UP_AFTER_MS` of waiting reaches the screen, which says it in its own words
 * (`state/import-problem.ts`, `Problems.svelte`).
 */
import type { BackendError } from '../state/backend.ts';

/** The reason of the refusal. */
export const SERVER_IMPORTS_BUSY = 'server_imports_busy';

/** The first wait when the server names none, in seconds. */
const FIRST_WAIT_SECONDS = 10;

/** The longest one wait, in seconds, however long the server asks or the doubling grows. */
const LONGEST_WAIT_SECONDS = 60;

/** How long the waits of one request add up to before its refusal is told, in milliseconds. */
export const GIVE_UP_AFTER_MS = 3 * 60_000;

/**
 * The waits before one request is sent again, in milliseconds, for the refusals it
 * meets in turn: `undefined` for a refusal that is not the server's lack of room for
 * an import, and once the waits would add up to more than `GIVE_UP_AFTER_MS`.
 */
export function importRoomWaits(): (error: BackendError) => number | undefined {
  let refused = 0;
  let waited = 0;
  return (error) => {
    if (error.status !== 429 || error.reason !== SERVER_IMPORTS_BUSY) return undefined;
    const asked = Math.max(error.retryAfter ?? FIRST_WAIT_SECONDS, 1);
    const wait = Math.min(asked * 2 ** refused, LONGEST_WAIT_SECONDS) * 1000;
    if (waited + wait > GIVE_UP_AFTER_MS) return undefined;
    refused += 1;
    waited += wait;
    return wait;
  };
}
