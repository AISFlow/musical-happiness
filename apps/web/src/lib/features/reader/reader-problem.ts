/** What a failure of the reader says to its reader, calmly. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/problems.ts';

export function readerProblem(error: unknown): string {
  if (!isBackendError(error)) return m.reader_problem_offline();
  if (error.reason === 'reader_url_refused') return m.reader_problem_refused();
  if (error.reason === 'reader_fetch_failed') return m.reader_problem_unreadable();
  if (error.reason === 'plan_limit') return m.reader_problem_plan();
  if (error.status === 429) return m.reader_problem_busy();
  if (error.status === 400) return m.reader_problem_invalid();
  if (error.status === 403) return m.reader_problem_forbidden();
  if (error.status === 404) return m.reader_problem_gone();
  return m.reader_problem_offline();
}
