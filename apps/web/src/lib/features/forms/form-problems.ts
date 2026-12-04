/**
 * What a board's admin is told when a change of its intake forms is refused:
 * that public links are off (for the organization or the server), which a form
 * that takes responses needs, or that the change was not saved.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/index.ts';

export function formProblem(error: unknown): string {
  if (
    isBackendError(error) &&
    (error.reason === 'public_links_off' || error.reason === 'sharing_disabled')
  ) {
    return m.boardform_public_off();
  }
  return m.boardform_failed();
}
