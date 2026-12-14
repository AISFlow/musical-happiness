/**
 * What a screen with no words of its own says for a failure (`state/problem-line.ts`):
 * never the server's English `title` or `detail`, which say the server's state to the
 * people who run it, but what the reader can do.
 */
import { describe, expect, it } from 'vitest';

import { m } from '$lib/i18n/paraglide/messages.js';
import { describeError } from '$lib/state/library.svelte.ts';
import { problemLine, reasonLine } from '$lib/state/problem-line.ts';
import { BackendError, type ErrorStatus } from '$lib/state/problems.ts';

const TITLE = 'Too many large request bodies at once';
const DETAIL = 'too many large request bodies are being read at once; retry later';

/** A refusal as the server words it, for people who run it. */
function refusal(status: ErrorStatus | 0, reason?: string): BackendError {
  return new BackendError(status, { title: TITLE, detail: DETAIL, reason });
}

const STATUSES: (ErrorStatus | 0)[] = [0, 400, 403, 404, 409, 413, 422, 429, 500, 503, 507];

describe('the line of a failure a screen has no words of its own for', () => {
  it('never carries the server’s title or detail, whatever the status', () => {
    for (const status of STATUSES) {
      const line = problemLine(refusal(status, 'large_bodies_busy'), () => 'not done');
      expect(line, String(status)).not.toContain(TITLE);
      expect(line, String(status)).not.toContain(DETAIL);
      expect(line, String(status)).not.toContain('large_bodies_busy');
    }
  });

  it('asks to check the connection when no answer came', () => {
    expect(problemLine(refusal(0), () => 'not done')).toBe(m.app_problem_network());
  });

  it('tells the plan apart from a permission', () => {
    expect(problemLine(refusal(403, 'plan_limit'), () => 'not done')).toBe(m.problem_plan());
    expect(problemLine(refusal(403), () => 'not done')).toBe(m.problem_forbidden());
  });

  it('asks to try again in a moment, and says no more, for a refusal of the moment', () => {
    expect(problemLine(refusal(429, 'large_bodies_busy'), () => 'not done')).toBe(
      m.problem_not_now(),
    );
    expect(problemLine(refusal(503, 'database_busy'), () => 'not done')).toBe(m.problem_not_now());
  });

  it('leaves what the screen says of its own to the screen', () => {
    expect(problemLine(refusal(400), () => 'not done')).toBe('not done');
    expect(problemLine(new Error('a step of the screen'), () => 'not done')).toBe('not done');
    expect(problemLine(refusal(400, 'toString'), () => 'not done')).toBe('not done');
  });

  it('maps every actionable problem reason to a calm, localized reader line', () => {
    const cases: [ErrorStatus, string, () => string][] = [
      [409, 'account_deletion_not_pending', m.problem_account_deletion_not_pending],
      [400, 'archive_unsupported_kind', m.problem_archive_unsupported_kind],
      [403, 'copy_out_disabled', m.problem_copy_out_disabled],
      [413, 'file_too_large', m.problem_file_too_large],
      [403, 'guest_invitations_disabled', m.problem_guest_invitations_disabled],
      [403, 'guest_role_limit', m.problem_guest_role_limit],
      [403, 'join_required', m.problem_join_required],
      [409, 'last_admin', m.problem_last_admin],
      [403, 'personal_space_not_publishable', m.problem_personal_space_not_publishable],
      [403, 'personal_space_only', m.problem_personal_space_only],
      [403, 'plan_limit', m.problem_plan],
      [403, 'public_links_off', m.problem_public_links_off],
      [413, 'request_too_large', m.problem_request_too_large],
      [403, 'sharing_disabled', m.problem_sharing_disabled],
      [507, 'storage_full', m.problem_storage_full],
      [403, 'template_not_joinable', m.problem_template_not_joinable],
      [400, 'too_many_computed_properties', m.problem_too_many_computed_properties],
      [400, 'unsupported_image_format', m.problem_unsupported_image_format],
      [422, 'unsupported_image_format', m.problem_unsupported_image_format],
      [409, 'version_conflict', m.problem_version_conflict],
    ];
    for (const [status, reason, expected] of cases) {
      const line = problemLine(refusal(status, reason), () => 'not done');
      expect(line, `${status} ${reason}`).toBe(expected());
      expect(line, `${status} ${reason}`).not.toContain(TITLE);
      expect(line, `${status} ${reason}`).not.toContain(DETAIL);
      expect(line, `${status} ${reason}`).not.toContain(reason);
      expect(reasonLine(refusal(status, reason)), `${status} ${reason}`).toBe(expected());
    }
  });

  it('reasonLine returns undefined for unmapped, transient, or prototype-key reasons', () => {
    expect(reasonLine(new Error('local error'))).toBeUndefined();
    expect(reasonLine(refusal(403))).toBeUndefined();
    expect(reasonLine(refusal(429, 'large_bodies_busy'))).toBeUndefined();
    expect(reasonLine(refusal(400, 'toString'))).toBeUndefined();
  });

  it('distinguishes request_too_large from file_too_large so JSON payloads never say file', () => {
    const reqLine = reasonLine(refusal(413, 'request_too_large'));
    const fileLine = reasonLine(refusal(413, 'file_too_large'));
    expect(reqLine).toBe(m.problem_request_too_large());
    expect(fileLine).toBe(m.problem_file_too_large());
    expect(reqLine).not.toBe(fileLine);
  });
});

describe('a failure of the library', () => {
  it('is said in the reader’s words, not the server’s', () => {
    const said = describeError(refusal(429, 'large_bodies_busy'));
    expect(said).toBe(m.problem_not_now());
    expect(describeError(refusal(500))).toBe(m.library_action_failed());
  });
});
