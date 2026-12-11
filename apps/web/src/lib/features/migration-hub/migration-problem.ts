/**
 * What the migration hub says when a step fails. Reading the file (the inspection)
 * changes nothing, and bringing it in (the commit) may have done part of it, so each
 * has its own words for a failure it cannot name; both name what the reader can act on
 * first: a password on the document, an author no longer to be matched.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { importProblem } from '$lib/state/import-problem.ts';
import { problemLine } from '$lib/state/problem-line.ts';
import { isBackendError } from '$lib/state/problems.ts';

/** A document with a password on it (422 `document_encrypted`): the reader can take it off. */
function encrypted(error: unknown): boolean {
  return isBackendError(error) && error.reason === 'document_encrypted';
}

/** An author map the server refused: a chosen member is gone, or the map is not one to take. */
function authorsRefused(error: unknown): boolean {
  return isBackendError(error) && error.status === 400 && !!error.refusalAt('/authorMap');
}

/** What a failed inspection of a file says. */
export function inspectProblem(error: unknown): string {
  if (encrypted(error)) return m.migrate_encrypted();
  return importProblem(error, (other) => problemLine(other, m.migrate_inspect_failed));
}

/** What a failed commit says. */
export function commitProblem(error: unknown): string {
  if (encrypted(error)) return m.migrate_encrypted();
  if (authorsRefused(error)) return m.migrate_author_gone();
  return importProblem(error, (other) => problemLine(other, m.app_problem_import));
}

/**
 * Whether the inspected upload stays to be committed again after this refusal: one
 * for a time (429), or for the authors, which the reader chooses again.
 */
export function keepsStagedUpload(error: unknown): boolean {
  return isBackendError(error) && (error.status === 429 || authorsRefused(error));
}
