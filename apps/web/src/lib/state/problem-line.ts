/**
 * The line a screen shows for a failure it has no words of its own for. Never the
 * server's `detail` or `title`: they are English, and say what the server knows for
 * the people who build and run it (`problems.ts`). The line says what the reader can
 * do: check the connection, ask for a permission or the plan, or try again.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from './problems.ts';

/**
 * Reader-actionable lines keyed by stable server `Problem.reason` codes.
 * Transient load/availability reasons (`large_bodies_busy`, `database_busy`, etc.)
 * are intentionally omitted so they fall through to `problem_not_now`.
 */
const REASON_LINES: Record<string, () => string> = {
  account_deletion_not_pending: () => m.problem_account_deletion_not_pending(),
  archive_unsupported_kind: () => m.problem_archive_unsupported_kind(),
  copy_out_disabled: () => m.problem_copy_out_disabled(),
  file_too_large: () => m.problem_file_too_large(),
  guest_invitations_disabled: () => m.problem_guest_invitations_disabled(),
  guest_role_limit: () => m.problem_guest_role_limit(),
  join_required: () => m.problem_join_required(),
  last_admin: () => m.problem_last_admin(),
  personal_space_not_publishable: () => m.problem_personal_space_not_publishable(),
  personal_space_only: () => m.problem_personal_space_only(),
  plan_limit: () => m.problem_plan(),
  public_links_off: () => m.problem_public_links_off(),
  request_too_large: () => m.problem_request_too_large(),
  sharing_disabled: () => m.problem_sharing_disabled(),
  storage_full: () => m.problem_storage_full(),
  template_not_joinable: () => m.problem_template_not_joinable(),
  too_many_computed_properties: () => m.problem_too_many_computed_properties(),
  unsupported_image_format: () => m.problem_unsupported_image_format(),
  version_conflict: () => m.problem_version_conflict(),
};

/**
 * Returns the localized reader-actionable line for a `BackendError` whose `reason` is
 * mapped in `REASON_LINES`, or `undefined` when the caller should apply its own fallback.
 */
export function reasonLine(error: unknown): string | undefined {
  if (!isBackendError(error) || !error.reason) return undefined;
  const line = Object.hasOwn(REASON_LINES, error.reason) ? REASON_LINES[error.reason] : undefined;
  return line?.();
}

export function problemLine(error: unknown, otherwise: () => string): string {
  if (!isBackendError(error)) return otherwise();
  if (error.status === 0) return m.app_problem_network();
  const byReason = reasonLine(error);
  if (byReason) return byReason;
  if (error.status === 403) return m.problem_forbidden();
  if (error.status === 404) return m.problem_gone();
  if (error.status === 429 || error.status === 503) return m.problem_not_now();
  return otherwise();
}
