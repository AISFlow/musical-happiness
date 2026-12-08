/**
 * `TrashDialog`: verifies active org retention rendering for both finite days and
 * indefinite (`null`) retention (ENTERPRISE).
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import TrashDialog from '$lib/features/shell/TrashDialog.svelte';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import type { Trash } from '$lib/state/trash.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

async function makeWorkspace(retentionDays: number | null) {
  const { world, readerId } = seedWorld(await loadTemplates());
  const backend = new MemoryBackend(world, readerId);
  const workspace = new Workspace({ backend, locale: () => 'en' });
  await workspace.load();
  if (workspace.info) {
    workspace.info = { ...workspace.info, trashRetentionDays: retentionDays };
  }
  return workspace;
}

function makeTrash(): Trash {
  return {
    items: [
      {
        id: 'item-1',
        title: 'Archived Board',
        deletedAt: Date.now() - 2 * 24 * 60 * 60 * 1000,
        deletedBy: '',
      },
    ],
    status: 'ready',
    hasMore: false,
    restoring: [],
    purging: [],
    emptying: false,
    canPurge: false,
    canEmpty: false,
    open: () => Promise.resolve(),
    more: () => Promise.resolve(),
    retry: () => Promise.resolve(),
    restore: () => Promise.resolve(true),
    purge: () => Promise.resolve(true),
    emptyAll: () => Promise.resolve(undefined),
  } as unknown as Trash;
}

describe('TrashDialog retention display', () => {
  it('renders finite days left from active org retention', async () => {
    const workspace = await makeWorkspace(14);
    expect(workspace.trashRetentionDays).toBe(14);
    render(TrashDialog, {
      props: {
        open: true,
        trash: makeTrash(),
        workspace,
        title: 'Trash',
        description: 'Items in the trash are permanently deleted after 14 days.',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    expect(screen.getByTestId('trash-days-left')).toHaveTextContent('12 days left');
  });

  it('renders indefinite retention cleanly when org retention is null', async () => {
    const workspace = await makeWorkspace(null);
    expect(workspace.trashRetentionDays).toBeNull();
    render(TrashDialog, {
      props: {
        open: true,
        trash: makeTrash(),
        workspace,
        title: 'Trash',
        description: 'Items in the trash are kept indefinitely.',
        untitled: '(Untitled)',
        testId: 'board-trash',
      },
    });
    expect(screen.getByTestId('trash-days-left')).toHaveTextContent('Kept indefinitely');
  });
});
