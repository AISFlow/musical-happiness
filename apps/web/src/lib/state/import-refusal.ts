/**
 * What an import the server refused with 429 tells its reader, by the reason the
 * server gives: an import of the reader's own still running (`import_running`) is
 * to wait for; otherwise the import is to start again a little later. The shell's
 * line and the Day One dialog say it with the shell's messages, which the page
 * holds before it is signed in (`importProblem` says the same for the library's
 * imports, with the board's).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { BackendError } from './problems.ts';

export function importRefused(error: BackendError): string {
  return error.reason === 'import_running'
    ? m.app_problem_import_running()
    : m.app_problem_import_later();
}
