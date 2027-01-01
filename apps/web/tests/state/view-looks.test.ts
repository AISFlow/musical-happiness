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

import { forgetUnscoped, forgetUser } from '../../src/app/last-workspace.ts';

/** The module as a page that was just loaded has it. */
async function freshPage(): Promise<typeof ViewLooks> {
  vi.resetModules();
  return import('$lib/state/view-looks.ts');
}

const note = (): string | null => localStorage.getItem('fvoci:view:reader');
/** What the browser tells this page once another tab has taken `key` away, or everything (`null`). */
const hear = (key: string | null, oldValue: string | null = null, storageArea = localStorage) =>
  window.dispatchEvent(new StorageEvent('storage', { key, oldValue, newValue: null, storageArea }));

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

  it('is remembered by this page once they have left, as far as it can tell that they have', async () => {
    const { signedInHere, signingInHere, wasSignedInHere } = await freshPage();
    const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    signedInHere({ id: 'unnoted' });
    full.mockRestore();
    expect(wasSignedInHere('unnoted')).toBe(false);
    hear('fvoci:view:reader', 'unnoted'); // another tab had room for the note
    expect(wasSignedInHere('unnoted')).toBe(true);
    signedInHere({ id: 'here' });
    forgetUnscoped();
    // And one who left in another tab, until they sign in on this one.
    hear('fvoci:view:reader', 'elsewhere');
    expect(['here', 'elsewhere'].map(wasSignedInHere)).toEqual([true, true]);
    signingInHere();
    expect(['here', 'elsewhere'].map(wasSignedInHere)).toEqual([true, false]);
  });

  it('is known to have been noted by another tab since, until they leave or someone is here', async () => {
    const { hasNewerReader, signedInHere, signingInHere } = await freshPage();
    const noted = (newValue: string) => {
      const told = { key: 'fvoci:view:reader', newValue, storageArea: localStorage };
      window.dispatchEvent(new StorageEvent('storage', told));
      return hasNewerReader();
    };
    expect(hasNewerReader()).toBe(false);
    expect(noted('u1')).toBe(true);
    hear('fvoci:view:reader', 'u1');
    expect(hasNewerReader()).toBe(false);
    expect(noted('u1')).toBe(true);
    signingInHere();
    expect(hasNewerReader()).toBe(false);
    expect(noted('u1')).toBe(true);
    signedInHere({ id: 'u2' });
    expect(hasNewerReader()).toBe(false);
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

  it('rolls back a write that races with cross-tab sign-out or account erasure', async () => {
    const { signedInHere, keepLook, lookKey } = await freshPage();
    signedInHere({ id: 'u1' });
    const key = lookKey('u1', 'sidebar-folds', 'w1:c1');
    let raced = false;
    const setSpy = vi.spyOn(Storage.prototype, 'setItem');
    setSpy.mockImplementation((k: string, v: string) => {
      setSpy.mockRestore();
      if (k === key) {
        raced = true;
        // Simulate another tab completing sign-out after keepLook's pre-check.
        forgetUnscoped();
      }
      localStorage.setItem(k, v);
    });
    try {
      expect(keepLook('u1', 'sidebar-folds', 'w1:c1', '1')).toBe(false);
      expect(raced).toBe(true);
      expect(localStorage.getItem(key)).toBeNull();
    } finally {
      setSpy.mockRestore();
    }

    // Reverse interleaving: forgetUser removes the reader marker before clearing look keys,
    // so a concurrent tab attempting keepLook mid-cleanup cannot resurrect any key.
    const next = await freshPage();
    next.signedInHere({ id: 'u1' });
    expect(next.keepLook('u1', 'sidebar-folds', 'w1:c1', '1')).toBe(true);
    let attemptedDuringForget = false;
    let writeResult: boolean | undefined;
    const removeSpy = vi.spyOn(Storage.prototype, 'removeItem');
    removeSpy.mockImplementation((k: string) => {
      removeSpy.mockRestore();
      localStorage.removeItem(k);
      if (k === 'fvoci:view:reader') {
        attemptedDuringForget = true;
        writeResult = next.keepLook('u1', 'sidebar-folds', 'w1:c2', '1');
      }
    });
    try {
      forgetUser('u1');
      expect(attemptedDuringForget).toBe(true);
      expect(writeResult).toBe(false);
      expect(localStorage.getItem(next.lookKey('u1', 'sidebar-folds', 'w1:c1'))).toBeNull();
      expect(localStorage.getItem(next.lookKey('u1', 'sidebar-folds', 'w1:c2'))).toBeNull();
    } finally {
      removeSpy.mockRestore();
    }
  });

  it('sweeps late fvoci:view:* keys idempotently on StorageEvents and blocks late revival of signed-out reader', async () => {
    const page = await freshPage();
    page.signedInHere({ id: 'u1' });
    const k1 = page.lookKey('u1', 'sidebar-folds', 'w1:c1');
    const k2 = page.lookKey('u1', 'canvas-viewport', 'plane');
    expect(page.keepLook('u1', 'sidebar-folds', 'w1:c1', '1')).toBe(true);
    // Simulate another tab removing `fvoci:view:reader` while a late key exists in this tab.
    localStorage.removeItem('fvoci:view:reader');
    localStorage.setItem(k2, '{"x":1}');
    hear('fvoci:view:reader', 'u1');
    expect(localStorage.getItem(k1)).toBeNull();
    expect(localStorage.getItem(k2)).toBeNull();
    // Repeating the same sweep and calling `signedInHere` late for `u1` must stay idempotent and never revive reader.
    page.signedInHere({ id: 'u1' });
    expect(note()).toBeNull();

    // Fresh page that has NOT noted `u1` yet receives sign-out StorageEvent before late shell mount:
    const latePage = await freshPage();
    localStorage.setItem(k1, '1');
    hear('fvoci:view:reader', 'u1');
    expect(localStorage.getItem(k1)).toBeNull();
    latePage.signedInHere({ id: 'u1' });
    expect(note()).toBeNull();

    // Second StorageEvent kind: `key === null` (`localStorage.clear()` from another tab) sweeps late keys too.
    localStorage.setItem(k2, '{"x":2}');
    hear(null);
    expect(localStorage.getItem(k2)).toBeNull();
  });

  it('ignores non-localStorage events and delayed sign-out events after a newer session wrote VIEW_READER', async () => {
    const page = await freshPage();
    page.signedInHere({ id: 'u2' });
    const u2Key = page.lookKey('u2', 'sidebar-folds', 'w1:c1');
    expect(page.keepLook('u2', 'sidebar-folds', 'w1:c1', '1')).toBe(true);

    // sessionStorage clear/removal must never touch localStorage view keys.
    hear(null, null, sessionStorage);
    expect(note()).toBe('u2');
    expect(localStorage.getItem(u2Key)).toBe('1');

    // Delayed sign-out StorageEvent for an earlier session (`u1`) arrives while `u2` is live:
    // must NOT wipe `u2`'s reader marker or view keys.
    hear('fvoci:view:reader', 'u1');
    expect(note()).toBe('u2');
    expect(localStorage.getItem(u2Key)).toBe('1');

    // Delayed clear event while `u2` is live must also leave `u2` intact.
    hear(null);
    expect(note()).toBe('u2');
    expect(localStorage.getItem(u2Key)).toBe('1');

    // Consecutive sessions: if `u2` signs out after `u1` was noted, neither `u1` nor `u2` may revive `VIEW_READER`.
    const multi = await freshPage();
    multi.signedInHere({ id: 'u1' });
    localStorage.setItem('fvoci:view:reader', 'u2');
    localStorage.removeItem('fvoci:view:reader');
    hear('fvoci:view:reader', 'u2');
    multi.signedInHere({ id: 'u1' });
    multi.signedInHere({ id: 'u2' });
    expect(note()).toBeNull();
  });
});
