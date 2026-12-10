/**
 * What a screen with no words of its own says for a failure (`state/problem-line.ts`):
 * never the server's English `title` or `detail`, which say the server's state to the
 * people who run it, but what the reader can do.
 */
import { describe, expect, it } from 'vitest';

import { m } from '$lib/i18n/paraglide/messages.js';
import { describeError } from '$lib/state/library.svelte.ts';
import { problemLine } from '$lib/state/problem-line.ts';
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
  });
});

describe('a failure of the library', () => {
  it('is said in the reader’s words, not the server’s', () => {
    const said = describeError(refusal(429, 'large_bodies_busy'));
    expect(said).toBe(m.problem_not_now());
    expect(describeError(refusal(500))).toBe(m.library_action_failed());
  });
});
