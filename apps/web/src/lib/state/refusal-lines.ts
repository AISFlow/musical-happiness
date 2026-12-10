/**
 * The lines a refusal of the server is told by where its own words would tell
 * the reader the server's state, with the shell's messages, which the page
 * holds before it is signed in.
 *
 * - `largeSaveRefused`: a save the server did not read for room (429
 *   `large_bodies_busy`) or pace (408 `request_too_slow`), or sent again under
 *   another account (412 `another_account`), once it is not sent again by itself
 *   any more (`api/large-bodies.ts`). Nothing was done, and what was written is
 *   kept where it was written: the line says so, and what to do.
 * - `importRefused`: an import refused with 429, by the reason the server
 *   gives: an import of the reader's own still running (`import_running`) is
 *   to wait for; otherwise the import is to start again a little later
 *   (`importProblem` says the same for the library's imports, with the
 *   board's messages).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  isBackendError,
  keepsWhatWasWritten,
  REQUEST_TOO_SLOW,
  type BackendError,
} from './problems.ts';

/**
 * The line of a save the server did not read (`keepsWhatWasWritten`): for room, or
 * sent again under another account than its own, it is not saved yet; for pace, the
 * connection was too slow. Undefined for any other error.
 */
export function largeSaveRefused(error: unknown): string | undefined {
  if (!isBackendError(error) || !keepsWhatWasWritten(error)) return undefined;
  return error.reason === REQUEST_TOO_SLOW
    ? m.app_problem_request_too_slow()
    : m.app_problem_large_bodies_busy();
}

export function importRefused(error: BackendError): string {
  return error.reason === 'import_running'
    ? m.app_problem_import_running()
    : m.app_problem_import_later();
}
