/**
 * "Load more" of a journal read by a public link. Where it fails, the rows loaded stay and the
 * same ones are asked for again; while the list is read anew, the cursor is of the rows shown
 * before, and asks for nothing until the list has one of its own.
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

/** The page at its first rows (`A`, more of them to ask for), and how its list is asked. */
async function opened() {
  const listEntries = vi.fn<SharedJournalApi['listEntries']>().mockResolvedValue(pageOf('A', 'a'));
  const api = { listEntries, listTags: () => Promise.resolve([{ tag: 'pcr', count: 2 }]) };
  const route = { kind: 'shared', boardId: 'j1', viewId: undefined, readToken: 'tok' };
  const router = { route, href: () => '#', go: vi.fn() } as unknown as Router;
  const backend = { sharedJournal: () => Promise.resolve(api) } as unknown as Backend;
  render(SharedJournalPage, { backend, containerId: 'j1', locale: 'en', router });
  const more = await screen.findByTestId('journal-load-more');
  expect(more).toBeEnabled();
  const asked = (): unknown[] => listEntries.mock.calls.map(([query]) => query?.beforeId);
  return { listEntries, more, asked };
}
const shown = (): (string | null)[] =>
  screen.getAllByTestId('journal-timeline-item').map((item) => item.getAttribute('data-entry-id'));

it('keeps the rows loaded where more of them fail to come, and asks for the same ones again', async () => {
  const { listEntries, more, asked } = await opened();
  listEntries.mockRejectedValueOnce(new Error('offline'));
  await fireEvent.click(more);
  const notice = await screen.findByTestId('shared-journal-more-failed');
  expect(notice).toHaveTextContent('This could not be loaded.');
  expect(shown()).toEqual(['A']);

  // The same button stays while it asks again, taking no second press, and keeps the focus where
  // that fails too; once the rows are there it goes, and the first of them has the focus.
  const again = screen.getByRole('button', { name: 'Try again' });
  again.focus();
  const reading = holdNext(listEntries);
  await fireEvent.click(again);
  expect(again).toHaveAttribute('aria-disabled', 'true');
  expect(notice).toHaveTextContent('Loading…');
  await fireEvent.click(again);
  reading.refuse(new Error('offline'));
  await waitFor(() => {
    expect(notice).toHaveTextContent('This could not be loaded.');
  });
  expect(again).toHaveFocus();
  expect(again).not.toHaveAttribute('aria-disabled');
  listEntries.mockResolvedValueOnce(pageOf('B'));
  await fireEvent.click(again);
  await waitFor(() => {
    expect(shown()).toEqual(['A', 'B']);
  });
  expect(again).not.toBeInTheDocument();
  await waitFor(() => {
    expect(screen.getAllByTestId('journal-timeline-item')[1]).toHaveFocus();
  });
  expect(asked()).toEqual([undefined, 'a', 'a', 'a']);
});

it.each([
  ['Load more', pageOf('A', 'b'), 'journal-load-more'],
  ['the timeline', pageOf('A'), 'timeline'],
  // Its rows are of the list before: a tag was pressed meanwhile.
  ['the timeline, the list being read anew', undefined, 'timeline'],
])('puts the focus on %s where asking again brings no row', async (_, page, place) => {
  const { listEntries, more } = await opened();
  listEntries.mockRejectedValueOnce(new Error('offline'));
  await fireEvent.click(more);
  const again = await screen.findByRole('button', { name: 'Try again' });
  again.focus();
  const reading = holdNext(listEntries);
  await fireEvent.click(again);
  if (!page) {
    holdNext(listEntries);
    await fireEvent.click(screen.getByTestId('journal-tag-filter'));
  }
  reading.answer(page ?? pageOf('B'));
  await waitFor(() => {
    expect(again).not.toBeInTheDocument();
    expect(place === 'timeline' ? screen.getByRole('complementary') : more).toHaveFocus();
  });
});

it('leaves the focus where the reader took it while the rows were asked for again', async () => {
  const { listEntries, more } = await opened();
  listEntries.mockRejectedValueOnce(new Error('offline'));
  await fireEvent.click(more);
  (await screen.findByRole('button', { name: 'Try again' })).focus();
  const reading = holdNext(listEntries);
  await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  screen.getByTestId('journal-month-filter').focus();
  reading.answer(pageOf('B'));
  await waitFor(() => {
    expect(shown()).toEqual(['A', 'B']);
  });
  await new Promise((resolve) => setTimeout(resolve));
  expect(screen.getByTestId('journal-month-filter')).toHaveFocus();
});

it('says nothing of rows that failed to come once the list is read anew', async () => {
  const { listEntries, more } = await opened();
  listEntries.mockRejectedValueOnce(new Error('offline'));
  await fireEvent.click(more);
  await screen.findByTestId('shared-journal-more-failed');
  await fireEvent.click(screen.getByTestId('journal-tag-filter'));
  await waitFor(() => {
    expect(listEntries).toHaveBeenLastCalledWith(expect.objectContaining({ tag: 'pcr' }));
  });
  expect(screen.queryByTestId('shared-journal-more-failed')).toBeNull();
});

it('asks for no more rows while the list is read anew, and reads one that failed again first', async () => {
  const { listEntries, more, asked } = await opened();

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
