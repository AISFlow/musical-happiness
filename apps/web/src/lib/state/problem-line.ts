/**
 * The line a screen shows for a failure it has no words of its own for. Never the
 * server's `detail` or `title`: they are English, and say what the server knows for
 * the people who build and run it (`problems.ts`). The line says what the reader can
 * do: check the connection, ask for a permission or the plan, or try again.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from './problems.ts';

export function problemLine(error: unknown, otherwise: () => string): string {
  if (!isBackendError(error)) return otherwise();
  if (error.status === 0) return m.app_problem_network();
  if (error.status === 403) {
    return error.reason === 'plan_limit' ? m.problem_plan() : m.problem_forbidden();
  }
  if (error.status === 404) return m.problem_gone();
  if (error.status === 429 || error.status === 503) return m.problem_not_now();
  return otherwise();
}
