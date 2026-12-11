/** Why a change to the organization's webhooks was refused, as the screen says it. */
import { describe, expect, it } from 'vitest';

import { refusalOf } from '$lib/features/organization/webhooks/words.ts';
import { BackendError } from '$lib/state/backend.ts';

const refused = (reason: string): string =>
  refusalOf(new BackendError(409, { detail: 'refused', reason }));

describe('a refused change to the webhooks', () => {
  it('names the ten of every organization only where that is the limit reached', () => {
    expect(refused('webhook_limit')).toContain('(10)');
    // A plan allows fewer (one, or two): its refusal names no number that is not its own.
    expect(refused('plan_limit')).not.toMatch(/\d/);
  });

  it('by the plan says so of both its refusals: no webhooks, or no more endpoints', () => {
    // A test of an endpoint after the organization moved down is refused too, and makes nothing.
    expect(refused('plan_limit')).toMatch(/\bwebhooks\b/);
    expect(refused('plan_limit')).toMatch(/\bendpoints\b/);
  });
});
