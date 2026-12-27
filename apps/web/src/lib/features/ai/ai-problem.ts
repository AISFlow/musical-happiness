/** Human words for the AI assistant's refusals (RFC 9457 reasons). */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';

export function assistProblem(error: unknown): string {
  if (!isBackendError(error)) return m.ai_refused_failed();
  if (error.status === 400 && error.refusalAt('/blockId')?.reason === 'too_long') {
    return m.ai_refused_too_long();
  }
  // What was picked is not in the body any more, or not yet: it was just written.
  if (error.status === 400 && error.refusalAt('/excerpt')) return m.ai_refused_excerpt();
  const said: Record<string, () => string> = {
    ai_disabled: m.ai_refused_disabled,
    ai_not_configured: m.ai_refused_not_configured,
    ai_key_unreadable: m.ai_refused_key_unreadable,
    ai_unavailable: m.ai_refused_unavailable,
    ai_refused: m.ai_refused_refused,
    ai_rate_limited: m.ai_refused_rate_limited,
    ai_provider_not_allowed: m.ai_refused_provider_not_allowed,
    ai_member_required: m.ai_refused_member_required,
    ai_model_not_allowed: m.ai_refused_model_not_allowed,
    plan_limit: m.problem_plan,
    // Only the workspace assistant reads like a search: what it read was cut off.
    search_unavailable: m.ai_qa_search_too_large,
  };
  const words = error.reason === undefined ? undefined : said[error.reason];
  if (words) return words();
  if (error.status === 429) return m.ai_refused_too_often();
  if (error.status === 404) return m.app_problem_load();
  return m.ai_refused_failed();
}

/**
 * Whether what was sent may have been done all the same: no answer came, or a gateway's in
 * its place (no problem of the server's own).
 */
export function answerLost(error: unknown): boolean {
  if (!isBackendError(error)) return true;
  return error.status === 0 || (error.status >= 500 && error.type === 'about:blank');
}
