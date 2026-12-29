/**
 * A live change to a journal's entries re-reads the rows the reader has loaded, as deep as
 * they go, in place (`liveJournalRows`): the rail keeps its depth, its cursor and the open
 * entry, the rows come fresh, and a burst of changes costs one re-read more at most.
 */
import { describe, expect, it, vi } from 'vitest';

import type { Change } from '$lib/state/backend.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';

import { held } from '../support/held.ts';
import { settle, setup, text } from './support.ts';

const DAY = 24 * 60 * 60 * 1000;
const NEWEST = Date.UTC(2026, 10, 30, 9, 0, 0);

/** A journal of `rows` entries a day apart (newest first in `ids`), and a store on it whose
 *  `listEntries` calls are counted and whose change messages the test can send. */
async function journalOf(rows: number) {
  const { workspace, world } = setup();
  await workspace.load();
  const api = await workspace.backend.journals?.();
  if (!api) throw new Error('the memory backend has journals');
  const journal = await api.createJournal(world.workspace.id, { title: 'Lab log' });
  const ids: string[] = [];
  for (let day = 0; day < rows; day += 1) {
    const entry = await api.createEntry(journal.id, {
      title: `Run ${day}`,
      recordedAt: NEWEST - day * DAY,
    });
    ids.push(entry.id);
  }
  vi.spyOn(workspace.backend, 'journals').mockResolvedValue(api);
  const list = api.listEntries.bind(api);
  const listed = vi.spyOn(api, 'listEntries');
  let tell: ((change: Change) => void) | undefined;
  const watch = workspace.backend.watchContainer.bind(workspace.backend);
  vi.spyOn(workspace.backend, 'watchContainer').mockImplementation((id, listener) => {
    if (id === journal.id) tell = listener;
    return watch(id, listener);
  });
  const store = new JournalStore(workspace, journal.id);
  await store.load();
  await store.loadMore();
  await store.loadMore();
  const changed = (entryId: string): void => {
    if (!tell) throw new Error('the store watches its journal');
    tell({ kind: 'journalEntries', containerId: journal.id, entryIds: [entryId] });
  };
  return { api, journal, ids, store, list, listed, changed };
}

/** The ids of the rows of the rail, in order. */
const rail = (store: JournalStore): string[] => store.entries.map((entry) => entry.id);

describe('JournalStore after a live change to its entries', () => {
  it('re-reads the three pages loaded in place, keeping the cursor and the open entry', async () => {
    const { api, journal, ids, store } = await journalOf(160);
    expect(rail(store)).toEqual(ids.slice(0, 150));
    expect(store.hasMore).toBe(true);
    const deep = ids[120] ?? '';
    store.showEntry(deep);
    const read = await api.getEntry(journal.id, deep);

    // The body of an entry of page 3 is written (as a room writes it, which is announced).
    await api.patchEntry(journal.id, deep, {
      readAt: read.updatedAt,
      body: text('the gel ran clean'),
    });
    await vi.waitFor(() => {
      expect(store.entries.find((entry) => entry.id === deep)?.previewText).toContain(
        'the gel ran clean',
      );
    });
    expect(rail(store)).toEqual(ids.slice(0, 150));
    expect(store.hasMore).toBe(true);
    expect(store.openEntry?.entryId).toBe(deep);
    expect(store.entriesStatus).toBe('ready');

    // The next page starts after row 150, as before the change.
    await store.loadMore();
    expect(rail(store)).toEqual(ids);
    expect(store.hasMore).toBe(false);
    store.close();
  });

  it('reads once, and once more, for a burst of changes', async () => {
    const { ids, store, listed, changed } = await journalOf(160);
    listed.mockClear();
    for (const id of ids.slice(0, 10)) changed(id);
    await vi.waitFor(() => {
      expect(listed).toHaveBeenCalledTimes(4);
    });
    await settle();
    // Two re-reads of 150 rows: 100 and 50 each.
    expect(listed.mock.calls.map(([, query]) => query?.limit)).toEqual([100, 50, 100, 50]);
    expect(rail(store)).toEqual(ids.slice(0, 150));
    store.close();
  });

  it('keeps a page more read while a re-read was under way', async () => {
    const { ids, store, changed } = await journalOf(160);
    changed(ids[0] ?? '');
    await store.loadMore();
    await vi.waitFor(() => {
      expect(rail(store)).toEqual(ids);
    });
    await settle();
    expect(rail(store)).toEqual(ids);
    expect(store.hasMore).toBe(false);
    store.close();
  });

  it('drops a re-read that a filter took the rail from', async () => {
    const { api, journal, ids, store, changed } = await journalOf(60);
    const read = await api.getEntry(journal.id, ids[5] ?? '');
    await api.patchEntry(journal.id, read.id, { readAt: read.updatedAt, tags: ['pcr'] });
    await settle();
    changed(read.id);
    store.setTagFilter('pcr');
    await vi.waitFor(() => {
      expect(rail(store)).toEqual([read.id]);
    });
    await settle();
    expect(rail(store)).toEqual([read.id]);
    expect(store.hasMore).toBe(false);
    store.close();
  });
});

describe('JournalStore asked for more rows while it reads its timeline anew', () => {
  /** Holds the next answer of `listEntries` until the test lets it through. */
  function holdNext({
    list,
    listed,
  }: Pick<Awaited<ReturnType<typeof journalOf>>, 'list' | 'listed'>) {
    const gate = held<undefined>();
    listed.mockImplementationOnce(async (...asked) => {
      await gate.promise;
      return list(...asked);
    });
    return () => {
      gate.answer(undefined);
    };
  }

  it.each([
    ['a reload', (store: JournalStore) => store.reloadEntries()],
    ['a load of it all', (store: JournalStore) => store.load()],
  ])('asks for none by the old cursor during %s, and goes on after it', async (_what, read) => {
    const made = await journalOf(160);
    const { ids, store, listed } = made;
    const letThrough = holdNext(made);
    listed.mockClear();
    const reading = read(store);
    expect(store.entriesStatus).toBe('loading');
    await store.loadMore();
    expect(store.loadingMore).toBe(false);
    letThrough();
    await reading;
    // The reading alone asked, for the first page: no row between it and an older one is left out.
    expect(listed.mock.calls.map(([, query]) => query?.beforeId)).toEqual([undefined]);
    expect(rail(store)).toEqual(ids.slice(0, 50));

    await store.loadMore();
    expect(rail(store)).toEqual(ids.slice(0, 100));
    expect([store.hasMore, store.loadingMore]).toEqual([true, false]);
    store.close();
  });

  it.each([
    ['the reload', [0, 1]],
    ['the page', [1, 0]],
  ])('drops a page on its way when a reload begins, %s answered first', async (_what, order) => {
    const made = await journalOf(160);
    const { ids, store, listed } = made;
    listed.mockClear();
    const letMore = holdNext(made);
    const more = store.loadMore();
    expect(store.loadingMore).toBe(true);
    const letReload = holdNext(made);
    const reading = store.reloadEntries();
    expect(store.loadingMore).toBe(false);
    await vi.waitFor(() => {
      expect(listed.mock.calls.map(([, query]) => query?.beforeId)).toEqual([
        expect.any(String),
        undefined,
      ]);
    });
    const answers = [
      { letThrough: letReload, answered: reading },
      { letThrough: letMore, answered: more },
    ];
    for (const { letThrough, answered } of order.flatMap((at) => answers[at] ?? [])) {
      letThrough();
      await answered;
    }
    expect(rail(store)).toEqual(ids.slice(0, 50));
    await store.loadMore();
    expect(rail(store)).toEqual(ids.slice(0, 100));
    store.close();
  });

  it('reads the rows of a filter whose reading failed before any more of them', async () => {
    const { api, journal, ids, store, listed } = await journalOf(60);
    const read = await api.getEntry(journal.id, ids[5] ?? '');
    await api.patchEntry(journal.id, read.id, { readAt: read.updatedAt, tags: ['pcr'] });
    await store.load();
    expect(store.hasMore).toBe(true);
    listed.mockRejectedValueOnce(new Error('offline'));
    store.setTagFilter('pcr');
    await vi.waitFor(() => {
      expect(store.entriesStatus).toBe('failed');
    });
    await store.loadMore();
    expect(rail(store)).toEqual([read.id]);
    expect([store.entriesStatus, store.hasMore]).toEqual(['ready', false]);
    store.close();
  });
});
