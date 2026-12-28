/**
 * The reader's store asks again as the view or the article changes: an answer to an
 * older question is dropped and its request given up, so a slow answer never draws
 * over a newer one, nor an earlier change of an item over a later one; leaving the
 * reader gives up what is still being asked.
 */
import { describe, expect, it, vi } from 'vitest';

import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import type {
  ReaderApi,
  ReaderFeed,
  ReaderHighlight,
  ReaderItem,
  ReaderItemChange,
  ReaderItemDetail,
  ReaderItemPage,
  ReaderItemQuery,
  ReaderRefreshAll,
} from '$lib/state/reader-types.ts';

function item(id: string, title = id): ReaderItem {
  return {
    id,
    workspaceId: 'ws',
    feedId: null,
    savedBy: 'u',
    sourceKind: 'clip',
    url: `https://example.com/${id}`,
    canonicalUrl: `https://example.com/${id}`,
    title,
    siteName: 'Example',
    author: '',
    excerpt: '',
    readingMinutes: 1,
    publishedAt: null,
    isRead: true,
    isStarred: false,
    isArchived: false,
    tags: [],
    highlightCount: 0,
    createdAt: 1,
    updatedAt: 1,
  };
}

interface Asked<T> {
  resolve: (value: T) => void;
  signal: AbortSignal | undefined;
}

function fakeApi() {
  const lists: Asked<ReaderItemPage>[] = [];
  const items: Asked<ReaderItemDetail>[] = [];
  const feedSignals: (AbortSignal | undefined)[] = [];
  const patchItem = vi.fn((_ws: string, id: string) => Promise.resolve(item(id)));
  const deleteItem = vi.fn(() => Promise.resolve());
  const itemsSpy = vi.fn(
    (_ws: string, _query: ReaderItemQuery, signal?: AbortSignal) =>
      new Promise<ReaderItemPage>((resolve) => lists.push({ resolve, signal })),
  );
  const feedsSpy = vi.fn((_ws: string, signal?: AbortSignal) => {
    feedSignals.push(signal);
    return Promise.resolve({
      feeds: [] as ReaderFeed[],
      counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
      feedLimit: 100,
      itemLimit: 5000,
    });
  });
  const api = {
    items: itemsSpy,
    item: vi.fn(
      (_ws: string, _id: string, signal?: AbortSignal) =>
        new Promise<ReaderItemDetail>((resolve) => items.push({ resolve, signal })),
    ),
    patchItem,
    deleteItem,
    feeds: feedsSpy,
  } as unknown as ReaderApi;
  return { api, lists, items, feedSignals, patchItem, deleteItem, itemsSpy, feedsSpy };
}

describe('the reader store', () => {
  it('drops the answer to a list asked before the last', async () => {
    const { api, lists } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const first = store.list({ view: 'inbox' });
    await vi.waitFor(() => {
      expect(lists).toHaveLength(1);
    });
    const second = store.list({ view: 'starred' });
    await vi.waitFor(() => {
      expect(lists).toHaveLength(2);
    });
    expect(lists[0]?.signal?.aborted).toBe(true);
    lists[1]?.resolve({ items: [item('new')], nextCursor: null });
    await second;
    lists[0]?.resolve({ items: [item('old')], nextCursor: null });
    await first;
    expect(store.items.map((one) => one.id)).toEqual(['new']);
    expect(store.filter.view).toBe('starred');
    expect(store.listing).toBe(false);
  });

  it('opens the article asked last, and marks it read', async () => {
    const { api, items, patchItem } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const first = store.show('a');
    await vi.waitFor(() => {
      expect(items).toHaveLength(1);
    });
    const second = store.show('b');
    await vi.waitFor(() => {
      expect(items).toHaveLength(2);
    });
    const unread = { ...item('b', 'B'), isRead: false };
    items[1]?.resolve({ item: unread, contentMarkdown: 'B', highlights: [] });
    await second;
    items[0]?.resolve({ item: item('a', 'A'), contentMarkdown: 'A', highlights: [] });
    await first;
    expect(store.open?.item.id).toBe('b');
    expect(store.open?.contentMarkdown).toBe('B');
    await vi.waitFor(() => {
      expect(patchItem).toHaveBeenCalledWith('ws', 'b', { isRead: true });
    });
  });

  it('serializes overlapping changes per item and preserves an earlier write when a later one fails', async () => {
    const { api } = fakeApi();
    const answers: { resolve: (value: ReaderItem) => void; reject: (err: unknown) => void }[] = [];
    api.patchItem = vi.fn(
      () =>
        new Promise<ReaderItem>((resolve, reject) => {
          answers.push({ resolve, reject });
        }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    store.items = [item('a')];
    const star = store.change(item('a'), { isStarred: true });
    const unstar = store.change(item('a'), { isStarred: false });
    await vi.waitFor(() => {
      expect(answers).toHaveLength(1);
    });
    answers[0]?.resolve({ ...item('a'), isStarred: true });
    await star;
    expect(store.items[0]?.isStarred).toBe(true);
    await vi.waitFor(() => {
      expect(answers).toHaveLength(2);
    });
    answers[1]?.resolve({ ...item('a'), isStarred: false });
    await unstar;
    expect(store.items[0]?.isStarred).toBe(false);

    // If a later overlapping patch fails, the earlier succeeded patch stays applied.
    answers.length = 0;
    const starAgain = store.change(item('a'), { isStarred: true });
    const archiveFails = store.change(item('a'), { isArchived: true });
    await vi.waitFor(() => {
      expect(answers).toHaveLength(1);
    });
    answers[0]?.resolve({ ...item('a'), isStarred: true });
    await starAgain;
    await vi.waitFor(() => {
      expect(answers).toHaveLength(2);
    });
    answers[1]?.reject(new Error('network error'));
    await archiveFails;
    expect(store.items[0]?.isStarred).toBe(true);
    expect(store.items[0]?.isArchived).toBe(false);
  });

  it('reconciles a stale in-flight list response against newer item mutations', async () => {
    const { api, lists } = fakeApi();
    api.patchItem = vi.fn((_ws: string, id: string, patch: ReaderItemChange) =>
      Promise.resolve({ ...item(id), ...patch }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const listing = store.list({ view: 'inbox' });
    await vi.waitFor(() => {
      expect(lists).toHaveLength(1);
    });

    await store.change(item('a'), { isStarred: true });
    await store.change(item('b'), { isArchived: true });

    // Stale list response captured before those mutations resolves now.
    lists[0]?.resolve({ items: [item('a'), item('b'), item('c')], nextCursor: null });
    await listing;
    expect(store.items.map((one) => [one.id, one.isStarred])).toEqual([
      ['a', true],
      ['c', false],
    ]);
  });

  it('gives up what is being asked when the reader is left', async () => {
    const { api, lists, items, feedSignals } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    void store.loadFeeds();
    void store.list({ view: 'inbox' });
    void store.show('a');
    await vi.waitFor(() => {
      expect(lists.length + items.length + feedSignals.length).toBe(3);
    });
    store.dispose();
    expect(feedSignals[0]?.aborted).toBe(true);
    expect(lists[0]?.signal?.aborted).toBe(true);
    expect(items[0]?.signal?.aborted).toBe(true);
  });

  it('resets opening to false when show(undefined) cancels an in-flight load', async () => {
    const { api, items } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const pending = store.show('a');
    await vi.waitFor(() => {
      expect(items).toHaveLength(1);
    });
    expect(store.opening).toBe(true);
    await store.show(undefined);
    expect(store.opening).toBe(false);
    items[0]?.resolve({ item: item('a'), contentMarkdown: 'A', highlights: [] });
    await pending;
    expect(store.opening).toBe(false);
    expect(store.open).toBeUndefined();
  });

  it('does not trigger follow-up feeds or items loads after dispose()', async () => {
    const { api, feedsSpy, itemsSpy } = fakeApi();
    let resolveClip: ((detail: ReaderItemDetail) => void) | undefined;
    api.clip = vi.fn(
      () =>
        new Promise<ReaderItemDetail>((resolve) => {
          resolveClip = resolve;
        }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const pending = store.clip('https://example.com/late');
    await vi.waitFor(() => {
      expect(resolveClip).toBeDefined();
    });
    store.dispose();
    resolveClip?.({ item: item('late'), contentMarkdown: 'Late', highlights: [] });
    await pending;
    expect(feedsSpy).not.toHaveBeenCalled();
    expect(itemsSpy).not.toHaveBeenCalled();
  });

  it('removes items immediately from the active view on archive or unstar', async () => {
    const { api } = fakeApi();
    api.patchItem = vi.fn((_ws: string, id: string, patch: ReaderItemChange) =>
      Promise.resolve({ ...item(id), ...patch }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api));

    store.filter = { view: 'inbox' };
    store.items = [item('a')];
    await store.change(item('a'), { isArchived: true });
    expect(store.items).toEqual([]);

    const starred = { ...item('b'), isStarred: true };
    store.filter = { view: 'starred' };
    store.items = [starred];
    await store.change(starred, { isStarred: false });
    expect(store.items).toEqual([]);

    const archived = { ...item('c'), isArchived: true };
    store.filter = { view: 'archive' };
    store.items = [archived];
    await store.change(archived, { isArchived: false });
    expect(store.items).toEqual([]);
  });

  it('keeps busy true while overlapping mutations are still in flight', async () => {
    const { api, lists } = fakeApi();
    let resolveRefresh: ((value: ReaderRefreshAll) => void) | undefined;
    api.refreshAll = vi.fn(
      () =>
        new Promise<ReaderRefreshAll>((resolve) => {
          resolveRefresh = resolve;
        }),
    );
    const hl: ReaderHighlight = {
      id: 'h1',
      itemId: 'a',
      createdBy: 'u',
      mine: true,
      quoteText: 'hello',
      note: '',
      color: 'yellow',
      startOffset: 0,
      endOffset: 5,
      fsrsCardId: null,
      createdAt: 1,
      updatedAt: 1,
    };
    api.highlight = vi.fn(() => Promise.resolve(hl));

    const store = new ReaderStore('ws', () => Promise.resolve(api));
    store.open = { item: item('a'), contentMarkdown: 'hello', highlights: [] };

    const refreshing = store.refreshAll();
    await vi.waitFor(() => {
      expect(resolveRefresh).toBeDefined();
    });
    expect(store.busy).toBe(true);

    await store.highlighting.add({ start: 0, end: 5, text: 'hello' }, '', 'yellow');
    expect(store.busy).toBe(true);

    resolveRefresh?.({ refreshed: [], remaining: 0 });
    await vi.waitFor(() => {
      expect(store.busy).toBe(false);
    });
    await vi.waitFor(() => {
      expect(lists).toHaveLength(1);
    });
    lists[0]?.resolve({ items: [], nextCursor: null });
    await refreshing;
  });

  it('deletes an item via remove() and clears open state', async () => {
    const { api, deleteItem } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const target = item('del-1');
    store.items = [target];
    store.open = { item: target, contentMarkdown: 'Hi', highlights: [] };

    const ok = await store.remove(target);
    expect(ok).toBe(true);
    expect(deleteItem).toHaveBeenCalledWith('ws', 'del-1');
    expect(store.items).toEqual([]);
    expect(store.open).toBeUndefined();
  });

  it('does not overwrite a newer filter selection when refreshAll loadFeeds settles late', async () => {
    const { api, lists, itemsSpy } = fakeApi();
    api.refreshAll = vi.fn(() => Promise.resolve({ refreshed: [], remaining: 0 }));
    let resolveFeeds!: () => void;
    api.feeds = vi.fn(
      () =>
        new Promise<Awaited<ReturnType<ReaderApi['feeds']>>>((resolve) => {
          resolveFeeds = () => {
            resolve({
              feeds: [],
              counts: { inboxUnread: 0, inbox: 0, starred: 1, archived: 0, total: 1 },
              feedLimit: 100,
              itemLimit: 5000,
            });
          };
        }),
    );

    const store = new ReaderStore('ws', () => Promise.resolve(api));
    expect(store.filter.view).toBe('inbox');

    const refreshing = store.refreshAll();
    await vi.waitFor(() => {
      expect(resolveFeeds).toBeDefined();
    });

    // While refreshAll's loadFeeds() is pending, user switches to Starred.
    const starredList = store.list({ view: 'starred' });
    await vi.waitFor(() => {
      expect(lists).toHaveLength(1);
    });
    const starredItem = { ...item('star-1', 'Starred'), isStarred: true };
    lists[0]?.resolve({ items: [starredItem], nextCursor: null });
    await starredList;
    expect(store.filter.view).toBe('starred');
    expect(store.items.map((one) => one.id)).toEqual(['star-1']);

    // Now loadFeeds() finishes: refreshAll must NOT revert the filter or re-request Inbox.
    resolveFeeds();
    await refreshing;
    expect(store.filter.view).toBe('starred');
    expect(store.items.map((one) => one.id)).toEqual(['star-1']);
    expect(itemsSpy).toHaveBeenCalledTimes(1);
  });
});
