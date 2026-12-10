/**
 * What a failed import of a file says, as its reader can act on it: the refusals only
 * an import gives (one running, the server's imports all taken, a file too large or not
 * an export), and `otherwise` for every other failure, which the screen says its own way.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from './problems.ts';

export function importProblem(error: unknown, otherwise: (error: unknown) => string): string {
  if (isBackendError(error)) {
    if (error.reason === 'import_running') return m.import_problem_busy();
    if (error.reason === 'server_imports_busy') return m.import_problem_server_busy();
    if (error.status === 413) return m.import_problem_too_large();
    if (error.status === 422) return m.import_problem_unreadable();
  }
  return otherwise(error);
}
