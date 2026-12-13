/**
 * Per-device sidebar category fold state (`features/shell/category-folds.svelte.ts`):
 * every device starts with all categories open, folds persist as one key per
 * `(reader, workspaceId, categoryId)` under `fvoci:view:`, concurrent tabs folding
 * different categories do not overwrite each other, deleted categories are pruned,
 * reads are cached, unrelated storage keys do not clobber unpersisted visit folds,
 * sign-out/erasure clears all keys without stale-tab writeback, and storage failures
 * stay in visit memory.
 */
import { cleanup, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { CategoryFolds, categoryFoldKey } from '$lib/features/shell/category-folds.svelte.ts';
import SidebarList from '$lib/features/shell/SidebarList.svelte';
import type * as ViewLooks from '$lib/state/view-looks.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { markUnconfirmedCategories } from '$lib/state/workspace-caches.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { forgetUnscoped, forgetUser } from '../../../src/app/last-workspace.ts';

afterEach(cleanup);

async function freshViewLooks(): Promise<typeof ViewLooks> {
  vi.resetModules();
  return import('$lib/state/view-looks.ts');
}

describe('per-device sidebar category folds', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('starts every category open, persists per category, and caches reads', async () => {
    const { signedInHere } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const folds = new CategoryFolds();
    expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(false);

    folds.setCollapsed('u1', 'w1', 'c1', true);
    expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(true);
    expect(localStorage.getItem(categoryFoldKey('u1', 'w1', 'c1'))).toBe('1');

    // Fresh instance simulates reload on the same device and caches subsequent reads.
    const reloaded = new CategoryFolds();
    const getSpy = vi.spyOn(Storage.prototype, 'getItem');
    try {
      expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(true);
      expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(true);
      expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(true);
      expect(getSpy).toHaveBeenCalledTimes(1);
    } finally {
      getSpy.mockRestore();
    }

    expect(reloaded.isCollapsed('u1', 'w1', 'c2')).toBe(false);
    expect(reloaded.isCollapsed('u1', 'w2', 'c1')).toBe(false);
    expect(reloaded.isCollapsed('u2', 'w1', 'c1')).toBe(false);

    // Unfolding removes the per-category storage key cleanly.
    reloaded.setCollapsed('u1', 'w1', 'c1', false);
    expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(false);
    expect(localStorage.getItem(categoryFoldKey('u1', 'w1', 'c1'))).toBeNull();
  });

  it('keeps concurrent folds of different categories in separate keys and prunes deleted ones', async () => {
    const { signedInHere } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const tab1 = new CategoryFolds();
    const tab2 = new CategoryFolds();
    tab1.setCollapsed('u1', 'w1', 'c1', true);
    tab2.setCollapsed('u1', 'w1', 'c2', true);

    const reloaded = new CategoryFolds();
    expect(reloaded.isCollapsed('u1', 'w1', 'c1')).toBe(true);
    expect(reloaded.isCollapsed('u1', 'w1', 'c2')).toBe(true);

    // Deleting c2 leaves c1 folded and removes c2's orphaned storage key.
    reloaded.prune('u1', 'w1', ['c1']);
    expect(localStorage.getItem(categoryFoldKey('u1', 'w1', 'c1'))).toBe('1');
    expect(localStorage.getItem(categoryFoldKey('u1', 'w1', 'c2'))).toBeNull();
  });

  it('clears folds on sign-out and account erasure and blocks stale-tab writeback', async () => {
    const { signedInHere } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const key1 = categoryFoldKey('u1', 'w1', 'c1');
    const key2 = categoryFoldKey('u1', 'w1', 'c2');
    const folds = new CategoryFolds();
    folds.setCollapsed('u1', 'w1', 'c1', true);
    expect(localStorage.getItem(key1)).toBe('1');

    forgetUnscoped();
    expect(localStorage.getItem(key1)).toBeNull();
    // Stale tab cannot write back after sign-out cleared `fvoci:view:reader`.
    folds.setCollapsed('u1', 'w1', 'c2', true);
    expect(localStorage.getItem(key2)).toBeNull();

    // Re-signing in on a fresh page and erasing the account clears folds too.
    const nextPage = await freshViewLooks();
    nextPage.signedInHere({ id: 'u1' });
    const afterSignIn = new CategoryFolds();
    afterSignIn.setCollapsed('u1', 'w1', 'c1', true);
    expect(localStorage.getItem(key1)).toBe('1');
    forgetUser('u1');
    expect(localStorage.getItem(key1)).toBeNull();
  });

  it('reconciles cross-tab fold changes over an existing visit override and ignores unrelated keys', async () => {
    const { signedInHere, lookKey } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const tab1 = new CategoryFolds();
    const tab2 = new CategoryFolds();
    // Tab 2 creates a local visit override first; tab 1 then flips the same category.
    tab2.setCollapsed('u1', 'w1', 'c1', true);
    expect(tab2.isCollapsed('u1', 'w1', 'c1')).toBe(true);

    tab1.setCollapsed('u1', 'w1', 'c1', false);
    tab2.syncFromStorage(categoryFoldKey('u1', 'w1', 'c1'));
    expect(tab2.isCollapsed('u1', 'w1', 'c1')).toBe(false);

    tab1.setCollapsed('u1', 'w1', 'c1', true);
    tab2.syncFromStorage(categoryFoldKey('u1', 'w1', 'c1'));
    expect(tab2.isCollapsed('u1', 'w1', 'c1')).toBe(true);

    // An unrelated view-look write (e.g. canvas viewport) never clears a visit-only fold.
    const spy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('quota exceeded', 'QuotaExceededError');
    });
    try {
      tab2.setCollapsed('u1', 'w1', 'c2', true);
      expect(spy).toHaveBeenCalled();
    } finally {
      spy.mockRestore();
    }
    tab2.syncFromStorage(lookKey('u1', 'canvas-viewport', 'v1'));
    expect(tab2.isCollapsed('u1', 'w1', 'c2')).toBe(true);
  });

  it('keeps folds for the current visit when localStorage throws', async () => {
    const { signedInHere } = await freshViewLooks();
    signedInHere({ id: 'u1' });

    const spy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('quota exceeded', 'QuotaExceededError');
    });
    try {
      const folds = new CategoryFolds();
      folds.setCollapsed('u1', 'w1', 'c1', true);
      expect(spy).toHaveBeenCalledWith(categoryFoldKey('u1', 'w1', 'c1'), '1');
      expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(true);
      folds.setCollapsed('u1', 'w1', 'c1', false);
      expect(folds.isCollapsed('u1', 'w1', 'c1')).toBe(false);
    } finally {
      spy.mockRestore();
    }
  });

  it('prunes folds in SidebarList only from confirmed server categories and never from cached snapshots or pending deletes', async () => {
    const { signedInHere } = await freshViewLooks();
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load(world.workspace.id);
    const wsId = workspace.info?.id;
    if (!wsId) throw new Error('expected workspace info');
    signedInHere({ id: readerId });

    // Create a custom category `c2` and fold it.
    await workspace.createCategory('Extra');
    const extra = workspace.categories.find((c) => c.name === 'Extra');
    if (!extra) throw new Error('expected Extra category');
    const extraKey = categoryFoldKey(readerId, wsId, extra.id);
    const orphanKey = categoryFoldKey(readerId, wsId, 'cat-deleted-elsewhere');
    const folds = new CategoryFolds();
    folds.setCollapsed(readerId, wsId, extra.id, true);
    folds.setCollapsed(readerId, wsId, 'cat-deleted-elsewhere', true);
    expect(localStorage.getItem(extraKey)).toBe('1');
    expect(localStorage.getItem(orphanKey)).toBe('1');

    // Simulate entering a stale cached workspace where the snapshot is unconfirmed:
    // even if `orphanKey` or `extra` is missing from the stale snapshot, SidebarList must NOT prune yet.
    const confirmedCategories = workspace.categories;
    workspace.categories = markUnconfirmedCategories(
      confirmedCategories.filter((c) => c.id !== extra.id),
    );
    render(SidebarList, {
      props: {
        workspace,
        containerId: undefined,
        containerHref: () => '/',
        canDeleteOpenContainer: false,
        onOpenContainer: vi.fn(),
        onNewCategory: vi.fn(),
        onRenameCategory: vi.fn(),
        onDeleteCategory: vi.fn(),
        onDeleteContainer: vi.fn(),
        onTemplateFromBoard: vi.fn(),
        onDuplicateContainer: vi.fn(),
      },
    });
    await Promise.resolve();
    expect(localStorage.getItem(extraKey)).toBe('1');
    expect(localStorage.getItem(orphanKey)).toBe('1');

    // Once server confirms categories, truly deleted `orphanKey` is pruned while live `extraKey` stays.
    workspace.categories = confirmedCategories;
    await waitFor(() => {
      expect(localStorage.getItem(orphanKey)).toBeNull();
    });
    expect(localStorage.getItem(extraKey)).toBe('1');

    // Trigger an optimistic delete that fails on the server: fold key MUST survive the in-flight optimistic removal and rollback.
    let rejectDelete!: (err: Error) => void;
    vi.spyOn(backend, 'deleteCategory').mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectDelete = reject;
        }),
    );
    const deleting = workspace.deleteCategory(extra.id);
    await Promise.resolve();
    expect(workspace.categories.some((c) => c.id === extra.id)).toBe(false);
    expect(localStorage.getItem(extraKey)).toBe('1');

    rejectDelete(new Error('refused'));
    await deleting;
    await waitFor(() => {
      expect(workspace.categories.some((c) => c.id === extra.id)).toBe(true);
    });
    expect(localStorage.getItem(extraKey)).toBe('1');
  });
});
