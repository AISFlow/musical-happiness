/**
 * "Load more" of a journal read by a public link, while its list is read anew: the cursor is
 * of the rows shown before, and asks for nothing until the list has one of its own.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { Router } from '../../src/app/router.svelte.ts';
import SharedJournalPage from '../../src/app/SharedJournalPage.svelte';
import type { Backend, JournalEntriesPage, SharedJournalApi } from '$lib/state/backend.ts';

import { holdNext } from '../support/held.ts';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const AT = Date.UTC(2026, 4, 10, 10);
const pageOf = (title: string, next?: string): JournalEntriesPage => ({
  entries: [
    {
      id: title,
      journalId: 'j1',
      title,
      recordedAt: AT,
      tags: ['pcr'],
      previewText: '',
      hasBody: false,
      tasksDone: 0,
      tasksTotal: 0,
      sealCount: 0,
      createdBy: '',
      modifiedBy: '',
      createdAt: AT,
      updatedAt: AT,
    },
  ],
  hasMore: next !== undefined,
  ...(next === undefined ? {} : { nextBeforeRecordedAt: AT, nextBeforeId: next }),
});

it('asks for no more rows while the list is read anew, and reads one that failed again first', async () => {
  const listEntries = vi.fn<SharedJournalApi['listEntries']>().mockResolvedValue(pageOf('A', 'a'));
  const api = { listEntries, listTags: () => Promise.resolve([{ tag: 'pcr', count: 2 }]) };
  const route = { kind: 'shared', boardId: 'j1', viewId: undefined, readToken: 'tok' };
  const router = { route, href: () => '#', go: vi.fn() } as unknown as Router;
  const backend = { sharedJournal: () => Promise.resolve(api) } as unknown as Backend;
  render(SharedJournalPage, { backend, containerId: 'j1', locale: 'en', router });
  const more = await screen.findByTestId('journal-load-more');
  expect(more).toBeEnabled();

  const reading = holdNext(listEntries);
  await fireEvent.click(screen.getByTestId('journal-tag-filter'));
  await waitFor(() => {
    expect(listEntries).toHaveBeenLastCalledWith(expect.objectContaining({ tag: 'pcr' }));
  });
  expect(more).toBeDisabled();
  reading.refuse(new Error('offline'));
  await waitFor(() => {
    expect(more).toBeEnabled();
  });

  listEntries.mockResolvedValueOnce(pageOf('B', 'b')).mockResolvedValueOnce(pageOf('C'));
  const asked = (): unknown[] => listEntries.mock.calls.map(([query]) => query?.beforeId);
  await fireEvent.click(more);
  await waitFor(() => {
    expect(screen.getByTestId('journal-timeline-item')).toHaveTextContent('B');
  });
  await fireEvent.click(more);
  await waitFor(() => {
    expect(screen.getAllByTestId('journal-timeline-item')).toHaveLength(2);
  });
  expect(asked()).toEqual([undefined, undefined, undefined, 'b']);
});
