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
  ReaderItem,
  ReaderItemDetail,
  ReaderItemPage,
  ReaderItemQuery,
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
  const patchItem = vi.fn((_ws: string, id: string) => Promise.resolve(item(id)));
  const api = {
    items: vi.fn(
      (_ws: string, _query: ReaderItemQuery, signal?: AbortSignal) =>
        new Promise<ReaderItemPage>((resolve) => lists.push({ resolve, signal })),
    ),
    item: vi.fn(
      (_ws: string, _id: string, signal?: AbortSignal) =>
        new Promise<ReaderItemDetail>((resolve) => items.push({ resolve, signal })),
    ),
    patchItem,
    feeds: vi.fn(() =>
      Promise.resolve({
        feeds: [],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 100,
        itemLimit: 5000,
      }),
    ),
  } as unknown as ReaderApi;
  return { api, lists, items, patchItem };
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

  it('keeps the answer to the later of two changes of an item', async () => {
    const { api } = fakeApi();
    const answers: ((value: ReaderItem) => void)[] = [];
    api.patchItem = vi.fn(() => new Promise<ReaderItem>((resolve) => answers.push(resolve)));
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    store.items = [item('a')];
    const star = store.change(item('a'), { isStarred: true });
    const unstar = store.change(item('a'), { isStarred: false });
    await vi.waitFor(() => {
      expect(answers).toHaveLength(2);
    });
    answers[1]?.({ ...item('a'), isStarred: false });
    await unstar;
    answers[0]?.({ ...item('a'), isStarred: true });
    await star;
    expect(store.items[0]?.isStarred).toBe(false);
  });

  it('gives up what is being asked when the reader is left', async () => {
    const { api, lists, items } = fakeApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    void store.list({ view: 'inbox' });
    void store.show('a');
    await vi.waitFor(() => {
      expect(lists.length + items.length).toBe(2);
    });
    store.dispose();
    expect(lists[0]?.signal?.aborted).toBe(true);
    expect(items[0]?.signal?.aborted).toBe(true);
  });
});
