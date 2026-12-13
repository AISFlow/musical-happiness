/**
 * Component tests for `listWorkspaceLibraryAnnotations` inside `PaperDetailPanel`
 * (`PaperAnnotationsSection`):
 * - lists PDF annotations for the selected library item, filtered by owner
 * - supports cursor pagination ("Load more annotations")
 * - offers retry on failure and stays hidden for workspace guests
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PaperDetailPanel from '$lib/features/library/PaperDetailPanel.svelte';
import type { LibraryAnnotation, LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import { LibraryStore } from '$lib/state/library.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const ITEM: LibraryItemView = {
  ownerId: 'owner-1',
  libraryId: 'users/42',
  itemKey: 'PAPER001',
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: 'Distributed Systems',
  pageCount: 10,
  ingestStatus: 'done',
  backlinkCount: 0,
  createdAt: 1,
  updatedAt: 1,
};

function makeAnnotation(
  key: string,
  overrides: Partial<LibraryAnnotation> = {},
): LibraryAnnotation {
  return {
    annotationKey: key,
    annotationType: 'highlight',
    itemKey: ITEM.itemKey,
    itemVersion: 1,
    libraryId: ITEM.libraryId,
    ownerId: ITEM.ownerId,
    pageLabel: '12',
    position: { pageIndex: 11 },
    text: `Highlighted passage ${key}`,
    comment: `Comment ${key}`,
    createdAt: 10,
    updatedAt: 10,
    ...overrides,
  };
}

async function openPanel(
  listAnnotations: NonNullable<LibraryApi['listAnnotations']>,
  guest = false,
) {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  if (guest && made.workspace.info) {
    made.workspace.info = { ...made.workspace.info, role: 'guest' };
  }
  const api = {
    listAnnotations,
    similarPapers: vi.fn().mockResolvedValue({ hits: [], vectors: 'vectors_off' }),
  } as unknown as LibraryApi;
  const store = new LibraryStore(shared.id, () => Promise.resolve(api));
  store.selected = {
    kind: 'item',
    ownerId: ITEM.ownerId,
    libraryId: ITEM.libraryId,
    itemKey: ITEM.itemKey,
  };
  store.detail = { item: ITEM, backlinks: [] };
  store.detailStatus = 'ready';
  render(PaperDetailPanel, {
    props: { workspace: made.workspace, store, onOpenBacklink: vi.fn() },
  });
  return { store, workspaceId: shared.id };
}

describe('PaperAnnotationsSection in PaperDetailPanel', () => {
  it('loads item annotations, filters by owner, and paginates with cursor', async () => {
    const listAnnotations = vi
      .fn()
      .mockResolvedValueOnce({
        annotations: [
          makeAnnotation('ANN00001'),
          makeAnnotation('ANN_OTHER', { ownerId: 'different-owner' }),
        ],
        nextCursor: 'cursor-2',
      })
      .mockResolvedValueOnce({
        annotations: [
          makeAnnotation('ANN00002', {
            annotationType: 'note',
            pageLabel: null,
            position: { pageIndex: 3 },
            text: null,
            comment: 'Second page note',
          }),
        ],
        nextCursor: null,
      });

    const { store, workspaceId } = await openPanel(listAnnotations);

    await screen.findByText('Highlighted passage ANN00001');
    expect(screen.queryByText('Highlighted passage ANN_OTHER')).toBeNull();
    expect(listAnnotations).toHaveBeenCalledWith(
      workspaceId,
      { libraryId: ITEM.libraryId, itemKey: ITEM.itemKey, limit: 200 },
      expect.any(AbortSignal),
    );

    await fireEvent.click(screen.getByTestId('library-annotations-more'));
    await screen.findByText('Second page note');
    expect(listAnnotations).toHaveBeenLastCalledWith(
      workspaceId,
      { libraryId: ITEM.libraryId, itemKey: ITEM.itemKey, limit: 200, after: 'cursor-2' },
      expect.any(AbortSignal),
    );
    expect(screen.queryByTestId('library-annotations-more')).toBeNull();
    expect(screen.getAllByTestId('library-annotation-item')).toHaveLength(2);
    store.dispose();
  });

  it('retries on failure and stays hidden for workspace guests', async () => {
    const flaky = vi
      .fn()
      .mockRejectedValueOnce(new BackendError(500, { detail: 'temporary failure' }))
      .mockResolvedValueOnce({ annotations: [makeAnnotation('ANN00003')], nextCursor: null });

    const first = await openPanel(flaky);
    await waitFor(() => {
      expect(screen.getByTestId('library-annotations-error')).toBeTruthy();
    });
    await fireEvent.click(screen.getByTestId('library-annotations-retry'));
    await screen.findByText('Highlighted passage ANN00003');
    first.store.dispose();
    cleanup();

    const guestSpy = vi.fn();
    const second = await openPanel(guestSpy, true);
    await Promise.resolve();
    expect(screen.queryByTestId('library-annotations-section')).toBeNull();
    expect(guestSpy).not.toHaveBeenCalled();
    second.store.dispose();
  });

  it('keeps Load more reachable when page 1 only has another owner annotations and a nextCursor', async () => {
    const listAnnotations = vi
      .fn()
      .mockResolvedValueOnce({
        annotations: [makeAnnotation('OTHER_ONLY', { ownerId: 'someone-else' })],
        nextCursor: 'cursor-page-2',
      })
      .mockResolvedValueOnce({
        annotations: [makeAnnotation('TARGET_ON_P2', { ownerId: ITEM.ownerId })],
        nextCursor: null,
      });

    const { store, workspaceId } = await openPanel(listAnnotations);

    const more = await screen.findByTestId('library-annotations-more');
    expect(more).toBeTruthy();
    expect(screen.queryByTestId('library-annotations-empty')).toBeNull();
    expect(screen.queryByText('Highlighted passage OTHER_ONLY')).toBeNull();
    expect(screen.getByTestId('library-annotations-section').textContent).not.toContain('(0)');

    await fireEvent.click(more);
    await screen.findByText('Highlighted passage TARGET_ON_P2');
    expect(listAnnotations).toHaveBeenLastCalledWith(
      workspaceId,
      { libraryId: ITEM.libraryId, itemKey: ITEM.itemKey, limit: 200, after: 'cursor-page-2' },
      expect.any(AbortSignal),
    );
    expect(screen.getByTestId('library-annotations-section').textContent).toContain('(1)');
    expect(screen.queryByTestId('library-annotations-more')).toBeNull();
    store.dispose();
  });

  it('does not refetch annotations when unrelated item metadata changes for the same item identity', async () => {
    const listAnnotations = vi.fn().mockResolvedValue({
      annotations: [makeAnnotation('ANN_STABLE')],
      nextCursor: null,
    });

    const { store } = await openPanel(listAnnotations);
    await screen.findByText('Highlighted passage ANN_STABLE');
    expect(listAnnotations).toHaveBeenCalledTimes(1);

    // Replace detail with a fresh item object carrying the same ownerId/libraryId/itemKey.
    store.detail = {
      item: { ...ITEM, title: 'Updated title', backlinkCount: 5 },
      backlinks: [],
    };
    await Promise.resolve();
    await Promise.resolve();
    expect(listAnnotations).toHaveBeenCalledTimes(1);
    expect(screen.getByText('Highlighted passage ANN_STABLE')).toBeTruthy();
    store.dispose();
  });
});
