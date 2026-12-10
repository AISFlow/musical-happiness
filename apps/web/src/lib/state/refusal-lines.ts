/**
 * The lines a refusal of the server is told by where its own words would tell
 * the reader the server's state, with the shell's messages, which the page
 * holds before it is signed in.
 *
 * - `largeSaveRefused`: a save the server did not read for room (429
 *   `large_bodies_busy`) or pace (408 `request_too_slow`), after it was sent
 *   again for a while (`api/large-bodies.ts`). Nothing was done, and what was
 *   written is kept where it was written: the line says so, and what to do.
 * - `importRefused`: an import refused with 429, by the reason the server
 *   gives: an import of the reader's own still running (`import_running`) is
 *   to wait for; otherwise the import is to start again a little later
 *   (`importProblem` says the same for the library's imports, with the
 *   board's messages).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  isBackendError,
  LARGE_BODIES_BUSY,
  REQUEST_TOO_SLOW,
  type BackendError,
} from './problems.ts';

/** The line of a large save the server did not read; undefined for any other error. */
export function largeSaveRefused(error: unknown): string | undefined {
  if (!isBackendError(error)) return undefined;
  if (error.reason === LARGE_BODIES_BUSY) return m.app_problem_large_bodies_busy();
  if (error.reason === REQUEST_TOO_SLOW) return m.app_problem_request_too_slow();
  return undefined;
}

export function importRefused(error: BackendError): string {
  return error.reason === 'import_running'
    ? m.app_problem_import_running()
    : m.app_problem_import_later();
}
