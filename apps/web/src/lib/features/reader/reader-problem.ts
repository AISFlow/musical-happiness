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

/** Fetching pages has a limit of its own, by the minute. */
export function snapshotProblem(error: unknown): string {
  return isBackendError(error) && error.status === 429
    ? m.reader_problem_fetches_used()
    : readerProblem(error);
}

/** Whether what was sent may have been done all the same: no answer of the server's own came. */
export function answerLost(error: unknown): boolean {
  if (!isBackendError(error)) return false;
  return error.status === 0 || (error.status >= 500 && error.type === 'about:blank');
}
