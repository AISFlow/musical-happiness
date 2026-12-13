/**
 * Per-device sidebar category fold state (`features/shell/category-folds.svelte.ts`):
 * every device starts with all categories open, folds persist under the user-scoped
 * `fvoci:view:` namespace, stay isolated across users, clear on sign-out and account
 * erasure without stale-tab writeback, sync across tabs, and fall back to visit memory
 * when storage throws.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { CategoryFolds, SIDEBAR_FOLDS_LOOK } from '$lib/features/shell/category-folds.svelte.ts';
import type * as ViewLooks from '$lib/state/view-looks.ts';

import { forgetUnscoped, forgetUser } from '../../../src/app/last-workspace.ts';

async function freshViewLooks(): Promise<typeof ViewLooks> {
  vi.resetModules();
  return import('$lib/state/view-looks.ts');
}

describe('per-device sidebar category folds', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('starts every category open and persists folded categories per reader and workspace', async () => {
    const { signedInHere, lookKey } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const folds = new CategoryFolds();
    expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(false);

    folds.setCollapsed('u1', 'w1', 'c1', true);
    expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(true);
    expect(localStorage.getItem(lookKey('u1', SIDEBAR_FOLDS_LOOK, 'w1'))).toBe('["c1"]');

    // Fresh instance simulates reload on the same device.
    const reloaded = new CategoryFolds();
    expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(true);
    expect(reloaded.isCollapsed('u1', 'w1', 'c2')).toBe(false);
    expect(reloaded.isCollapsed('u1', 'w2', 'c1')).toBe(false);
    expect(reloaded.isCollapsed('u2', 'w1', 'c1')).toBe(false);

    // Unfolding the last folded category removes the storage key cleanly.
    reloaded.setCollapsed('u1', 'w1', 'c1', false);
    expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(false);
    expect(localStorage.getItem(lookKey('u1', SIDEBAR_FOLDS_LOOK, 'w1'))).toBeNull();
  });

  it('clears folds on sign-out and account erasure and blocks stale-tab writeback', async () => {
    const { signedInHere, lookKey } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const key = lookKey('u1', SIDEBAR_FOLDS_LOOK, 'w1');
    const folds = new CategoryFolds();
    folds.setCollapsed('u1', 'w1', 'c1', true);
    expect(localStorage.getItem(key)).toBe('["c1"]');

    forgetUnscoped();
    expect(localStorage.getItem(key)).toBeNull();
    // Stale tab cannot write back after sign-out cleared `fvoci:view:reader`.
    folds.setCollapsed('u1', 'w1', 'c2', true);
    expect(localStorage.getItem(key)).toBeNull();

    // Re-signing in on a fresh page and erasing the account clears folds too.
    const nextPage = await freshViewLooks();
    nextPage.signedInHere({ id: 'u1' });
    const afterSignIn = new CategoryFolds();
    afterSignIn.setCollapsed('u1', 'w1', 'c1', true);
    expect(localStorage.getItem(key)).toBe('["c1"]');
    forgetUser('u1');
    expect(localStorage.getItem(key)).toBeNull();
  });

  it('updates reactively on cross-tab storage sync', async () => {
    const { signedInHere, lookKey } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const tab1 = new CategoryFolds();
    const tab2 = new CategoryFolds();
    tab1.setCollapsed('u1', 'w1', 'c1', true);
    tab2.syncFromStorage(lookKey('u1', SIDEBAR_FOLDS_LOOK, 'w1'));
    expect(tab2.isCollapsed('u1', 'w1', 'c1')).toBe(true);

    tab1.setCollapsed('u1', 'w1', 'c1', false);
    tab2.syncFromStorage(lookKey('u1', SIDEBAR_FOLDS_LOOK, 'w1'));
    expect(tab2.isCollapsed('u1', 'w1', 'c1')).toBe(false);
  });

  it('keeps folds for the current visit when localStorage throws', () => {
    const spy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('quota exceeded', 'QuotaExceededError');
    });
    try {
      const folds = new CategoryFolds();
      folds.setCollapsed('u1', 'w1', 'c1', true);
      expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(true);
      folds.setCollapsed('u1', 'w1', 'c1', false);
      expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(false);
    } finally {
      spy.mockRestore();
    }
  });
});
