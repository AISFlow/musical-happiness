/**
 * Who this device is signed in as, for the ways of looking at a view it
 * keeps (lib/state/view-looks.ts): noted as the server tells the page of an
 * account, once an account. A copy of the same account (a profile read
 * again, a screen that comes back) notes nothing again, so that a tab whose
 * session another tab ended does not note itself back after the forget;
 * signing in again loads the page anew (app/sign-in-flow.ts).
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type * as ViewLooks from '$lib/state/view-looks.ts';

import { forgetUnscoped } from '../../src/app/last-workspace.ts';

/** The module as a page that was just loaded has it. */
async function freshPage(): Promise<typeof ViewLooks> {
  vi.resetModules();
  return import('$lib/state/view-looks.ts');
}

const note = (): string | null => localStorage.getItem('fvoci:view:reader');

describe('who this device is signed in as', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('is noted as the server tells the page, and keeps a look for them alone', async () => {
    const { signedInHere, keepLook } = await freshPage();
    expect(keepLook('u1', 'canvas-viewport', 'plane', '{}')).toBe(false);
    signedInHere(undefined);
    expect(note()).toBeNull();
    signedInHere({ id: 'u1' });
    expect(note()).toBe('u1');
    expect(keepLook('u1', 'canvas-viewport', 'plane', '{}')).toBe(true);
    expect(keepLook('u2', 'canvas-viewport', 'plane', '{}')).toBe(false);
    expect(keepLook(undefined, 'canvas-viewport', 'plane', '{}')).toBe(false);
  });

  it('is not noted back by a tab whose session another tab ended, as its account is read again', async () => {
    const { signedInHere, keepLook } = await freshPage();
    signedInHere({ id: 'u1' });
    // Another tab signs out; this one reads its account again, as a change of a profile does.
    forgetUnscoped();
    signedInHere({ id: 'u1' });
    expect(note()).toBeNull();
    expect(keepLook('u1', 'canvas-viewport', 'plane', '{}')).toBe(false);
    // Told of another account (a load of this page after another signed in): noted.
    signedInHere({ id: 'u2' });
    expect(note()).toBe('u2');
  });

  it('removes a stored look when passed null, only while signed in as that reader', async () => {
    const { signedInHere, keepLook, lookKey } = await freshPage();
    signedInHere({ id: 'u1' });
    const key = lookKey('u1', 'sidebar-folds', 'w1');
    expect(keepLook('u1', 'sidebar-folds', 'w1', '["c1"]')).toBe(true);
    expect(localStorage.getItem(key)).toBe('["c1"]');
    expect(keepLook('u2', 'sidebar-folds', 'w1', null)).toBe(false);
    expect(localStorage.getItem(key)).toBe('["c1"]');
    expect(keepLook('u1', 'sidebar-folds', 'w1', null)).toBe(true);
    expect(localStorage.getItem(key)).toBeNull();
  });
});
