/**
 * The reader's imports and the races its store closes: a next page is of the filter
 * whose first page was read; a list asked before a deletion never brings the item back;
 * nothing is sent once the reader is left while its client was loading; a highlight
 * answered twice is kept once; an import is said and read again; the pages of imported
 * bookmarks are asked five at a time, a batch moves on past those that could not be read
 * and a late answer about one leaves what was changed of it since; an import says what it
 * was refused for; and an article that fails to open has a way back, on the first screen,
 * while one whose page is fetched keeps the focus.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderImport from '$lib/features/reader/ReaderImport.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
import ReaderScreenHarness from './ReaderScreenHarness.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type {
  ReaderApi,
  ReaderHighlight,
  ReaderItem,
  ReaderItemPage,
  ReaderItemQuery,
  ReaderSnapshots,
} from '$lib/state/reader-types.ts';

afterEach(cleanup);

function item(id: string, overrides: Partial<ReaderItem> = {}): ReaderItem {
  return {
    id,
    workspaceId: 'ws',
    feedId: null,
    savedBy: 'u',
    sourceKind: 'clip',
    url: `https://example.com/${id}`,
    canonicalUrl: `https://example.com/${id}`,
    title: id,
    siteName: '',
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
    ...overrides,
  };
}

/** An item an import kept with no page read. */
function imported(id: string): ReaderItem {
  return item(id, { canonicalUrl: '', readingMinutes: 0 });
}

function highlight(id: string): ReaderHighlight {
  return {
    id,
    itemId: 'a',
    createdBy: 'u',
    mine: true,
    quoteText: 'q',
    note: '',
    color: 'yellow',
    startOffset: 0,
    endOffset: 1,
    fsrsCardId: null,
    createdAt: 1,
    updatedAt: 1,
  };
}

const NO_FEEDS = {
  feeds: [],
  counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
  feedLimit: 200,
  itemLimit: 20000,
};

function api(overrides: Partial<ReaderApi>): ReaderApi {
  return {
    feeds: vi.fn(() => Promise.resolve(NO_FEEDS)),
    items: vi.fn(() => Promise.resolve({ items: [], nextCursor: null })),
    ...overrides,
  } as unknown as ReaderApi;
}

describe('the reader store', () => {
  it('reads the first page of a filter whose first page failed, not the last cursor', async () => {
    const asked: ReaderItemQuery[] = [];
    const items = vi.fn((_ws: string, query: ReaderItemQuery): Promise<ReaderItemPage> => {
      asked.push(query);
      if (query.view === 'starred' && asked.length === 2) {
        return Promise.reject(new BackendError(500, { detail: 'down' }));
      }
      return Promise.resolve({ items: [item(`p${asked.length}`)], nextCursor: 'c1' });
    });
    const store = new ReaderStore('ws', () => Promise.resolve(api({ items })));
    await store.list({ view: 'inbox' });
    await store.list({ view: 'starred' });
    expect(store.items.map((one) => one.id)).toEqual(['p1']);
    await store.list(store.filter, true);
    expect(asked[2]).toMatchObject({ view: 'starred', cursor: undefined });
    expect(store.items.map((one) => one.id)).toEqual(['p3']);
    await store.list(store.filter, true);
    expect(asked[3]).toMatchObject({ view: 'starred', cursor: 'c1' });
  });

  it('never shows an item again from a list asked before it was deleted', async () => {
    let answer: (page: ReaderItemPage) => void = () => undefined;
    const items = vi.fn(
      () =>
        new Promise<ReaderItemPage>((resolve) => {
          answer = resolve;
        }),
    );
    const deleteItem = vi.fn(() => Promise.resolve());
    const store = new ReaderStore('ws', () => Promise.resolve(api({ items, deleteItem })));
    store.items = [item('a'), item('b')];
    const listing = store.list({ view: 'inbox' });
    await vi.waitFor(() => {
      expect(items).toHaveBeenCalledOnce();
    });
    expect(await store.remove(item('a'))).toBe(true);
    answer({ items: [item('a'), item('b')], nextCursor: null });
    await listing;
    expect(store.items.map((one) => one.id)).toEqual(['b']);
    expect(store.listing).toBe(false);
  });

  it('sends nothing once the reader is left while its client was loading', async () => {
    const patchItem = vi.fn(() => Promise.resolve(item('a')));
    const clip = vi.fn(() => Promise.reject(new Error('not sent')));
    let ready: (value: ReaderApi) => void = () => undefined;
    const loading = new Promise<ReaderApi>((resolve) => {
      ready = resolve;
    });
    const store = new ReaderStore('ws', () => loading);
    const change = store.change(item('a'), { isStarred: true });
    const clipping = store.clip('https://example.com/new');
    store.dispose();
    ready(api({ patchItem, clip }));
    await Promise.all([change, clipping]);
    expect(patchItem).not.toHaveBeenCalled();
    expect(clip).not.toHaveBeenCalled();
  });

  it('keeps a highlight answered by its detail and by its making once', async () => {
    const made = highlight('h1');
    const createHighlight = vi.fn(() => Promise.resolve(made));
    const store = new ReaderStore('ws', () => Promise.resolve(api({ highlight: createHighlight })));
    store.open = { item: item('a'), contentMarkdown: 'q', highlights: [made] };
    await store.highlighting.add({ start: 0, end: 1, text: 'q' }, '', 'yellow');
    expect(store.open.highlights.map((one) => one.id)).toEqual(['h1']);
  });

  it('says what an import did and reads the feeds and the inbox again', async () => {
    const importOpml = vi.fn(() =>
      Promise.resolve({
        added: 2,
        existing: 1,
        skipped: 1,
        overLimit: 0,
        warnings: [{ code: 'refused_address' as const, entry: 'https://10.0.0.1/rss' }],
        warningsLeftOut: 0,
      }),
    );
    const feeds = vi.fn(() => Promise.resolve(NO_FEEDS));
    const items = vi.fn(() => Promise.resolve({ items: [imported('x')], nextCursor: null }));
    const store = new ReaderStore('ws', () => Promise.resolve(api({ importOpml, feeds, items })));
    const file = new File(['<opml/>'], 'feedly.opml');
    const done = await store.importFile('opml', file);
    expect(importOpml).toHaveBeenCalledWith('ws', file);
    expect(done?.added).toBe(2);
    expect(store.notice).toContain('2');
    expect(feeds).toHaveBeenCalled();
    expect(store.items.map((one) => one.id)).toEqual(['x']);
  });

  it('asks for the pages of at most five imported items and shows them read', async () => {
    const snapshot = vi.fn((_ws: string, ids: string[]) =>
      Promise.resolve({ items: ids.map((id) => item(id)), missed: [] }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot })));
    store.items = [item('read'), ...['1', '2', '3', '4', '5', '6'].map(imported)];
    expect(store.withoutPages.map((one) => one.id)).toEqual(['1', '2', '3', '4', '5']);
    expect(await store.snapshot(store.withoutPages)).toBe(true);
    expect(snapshot).toHaveBeenCalledWith('ws', ['1', '2', '3', '4', '5']);
    expect(store.withoutPages.map((one) => one.id)).toEqual(['6']);
    expect(await store.snapshot([item('read')])).toBe(false);
    expect(snapshot).toHaveBeenCalledOnce();
  });

  it('leaves an article being opened alone when a snapshot of the one shown ends', async () => {
    let answer: (read: { items: ReaderItem[]; missed: [] }) => void = () => undefined;
    const snapshot = vi.fn(
      () =>
        new Promise<{ items: ReaderItem[]; missed: [] }>((resolve) => {
          answer = resolve;
        }),
    );
    const opened: string[] = [];
    const itemOf = vi.fn((_ws: string, id: string) => {
      opened.push(id);
      return new Promise<never>(() => undefined);
    });
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot, item: itemOf })));
    store.open = { item: imported('a'), contentMarkdown: 'noted', highlights: [] };
    const reading = store.snapshot([imported('a')]);
    await vi.waitFor(() => {
      expect(snapshot).toHaveBeenCalledOnce();
    });
    void store.show('b');
    await vi.waitFor(() => {
      expect(opened).toEqual(['b']);
    });
    answer({ items: [item('a')], missed: [] });
    await reading;
    expect(opened).toEqual(['b']);
    expect(store.opening).toBe(true);
  });

  it('moves a batch on past the pages that could not be read, and names them', async () => {
    const snapshot = vi.fn((_ws: string, ids: string[]) =>
      Promise.resolve({
        items: ids.map(imported),
        missed: ids.map((itemId) => ({ itemId, code: 'http_404' })),
      }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot })));
    store.items = ['1', '2', '3', '4', '5', '6', '7'].map(imported);
    expect(await store.snapshot(store.withoutPages)).toBe(false);
    expect(store.unfetched.map((one) => one.id)).toEqual(['1', '2', '3', '4', '5']);
    expect(store.withoutPages.map((one) => one.id)).toEqual(['6', '7']);
    await store.snapshot(store.unfetched.slice(0, 1));
    expect(snapshot).toHaveBeenLastCalledWith('ws', ['1']);
  });

  it('asks again for a page past the fetches allowed, which was not tried', async () => {
    const snapshot = vi.fn((_ws: string, ids: string[]) =>
      Promise.resolve({
        items: ids.map(imported),
        missed: ids.map((itemId) => ({ itemId, code: 'busy' })),
      }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot })));
    store.items = ['1', '2'].map(imported);
    await store.snapshot(store.withoutPages);
    expect(store.unfetched).toEqual([]);
    expect(store.withoutPages.map((one) => one.id)).toEqual(['1', '2']);
  });

  it('offers no more an item answered gone, and says when the fetches are used up', async () => {
    const snapshot = vi.fn((_ws: string, ids: string[]) =>
      Promise.resolve({
        items: ids.filter((id) => id !== '1').map(imported),
        missed: [
          { itemId: '1', code: 'gone' },
          { itemId: '2', code: 'http_404' },
        ],
      }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot })));
    store.items = ['1', '2', '3'].map(imported);
    store.open = { item: imported('1'), contentMarkdown: 'Noted.', highlights: [] };
    await store.snapshot(store.withoutPages);
    expect(store.open, 'the article open is gone too').toBeUndefined();
    expect(store.unfetched.map((one) => one.id)).toEqual(['2']);
    expect(store.withoutPages.map((one) => one.id)).toEqual(['3']);
    expect(store.items.map((one) => one.id)).toEqual(['2', '3']);
    snapshot.mockRejectedValueOnce(new BackendError(429, { detail: 'too many attempts' }));
    await store.snapshot(store.withoutPages);
    expect(store.notice).toBe(m.reader_problem_fetches_used());
  });

  it('keeps a star given while a page that could not be read was asked for', async () => {
    let answer: (read: {
      items: ReaderItem[];
      missed: { itemId: string; code: string }[];
    }) => void = () => undefined;
    const snapshot = vi.fn(
      () =>
        new Promise<{ items: ReaderItem[]; missed: { itemId: string; code: string }[] }>(
          (resolve) => {
            answer = resolve;
          },
        ),
    );
    const patchItem = vi.fn((_ws: string, id: string, change: { isStarred?: boolean }) =>
      Promise.resolve({ ...imported(id), ...change }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ snapshot, patchItem })));
    store.items = [imported('a')];
    const reading = store.snapshot(store.items);
    await vi.waitFor(() => {
      expect(snapshot).toHaveBeenCalledOnce();
    });
    await store.change(imported('a'), { isStarred: true });
    expect(store.items[0]?.isStarred).toBe(true);
    answer({ items: [imported('a')], missed: [{ itemId: 'a', code: 'timeout' }] });
    await reading;
    expect(store.items[0]?.isStarred).toBe(true);
  });

  it('says what an import was refused for, and a search as the reader does', async () => {
    const tooLong = new BackendError(422, { detail: 'the search took too long' });
    const items = vi.fn(() => Promise.reject(tooLong));
    const importBookmarks = vi.fn(() => Promise.reject(new BackendError(422, { detail: 'no' })));
    const importOpml = vi.fn(() =>
      Promise.reject(new BackendError(429, { detail: 'full', reason: 'server_imports_busy' })),
    );
    const store = new ReaderStore('ws', () =>
      Promise.resolve(api({ items, importBookmarks, importOpml })),
    );
    await store.list({ view: 'all', q: 'calm' });
    expect(store.notice).not.toBe(m.import_problem_unreadable());
    await store.importFile('bookmarks', new File(['x'], 'b.html'));
    expect(store.notice).toBe(m.import_problem_unreadable());
    await store.importFile('opml', new File(['x'], 'f.opml'));
    expect(store.notice).toBe(m.import_problem_server_busy());
  });
});

describe('the reader import panel', () => {
  it('imports the file chosen, says the outcome and lists what it skipped', async () => {
    const importBookmarks = vi.fn(() =>
      Promise.resolve({
        added: 1,
        existing: 0,
        skipped: 1,
        overLimit: 0,
        warnings: [{ code: 'refused_address' as const, entry: 'https://127.0.0.1/admin' }],
        warningsLeftOut: 0,
      }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(api({ importBookmarks })));
    render(ReaderImport, { props: { store } });
    const input = screen.getByTestId<HTMLInputElement>('reader-import-bookmarks');
    const file = new File(['<DT><A HREF="https://example.com">x</A>'], 'bookmarks.html');
    Object.defineProperty(input, 'files', { value: [file], configurable: true });
    await fireEvent.change(input);
    await waitFor(() => {
      expect(screen.getByTestId('reader-import-result').textContent).toBe(
        '1 added, 0 already here, 1 skipped.',
      );
    });
    expect(importBookmarks).toHaveBeenCalledWith('ws', file);
    expect(screen.getByTestId('reader-import-warnings').textContent).toContain(
      'https://127.0.0.1/admin',
    );
  });
});

describe('the reader screen', () => {
  it('offers the way back to the list when the article asked for cannot be read', async () => {
    const hadResizeObserver = 'ResizeObserver' in globalThis;
    const before = globalThis.ResizeObserver;
    if (!hadResizeObserver) {
      globalThis.ResizeObserver = class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      };
    }
    try {
      const reading = api({
        item: vi.fn(() => Promise.reject(new BackendError(404, { detail: 'gone' }))),
      });
      const onOpen = vi.fn();
      render(ReaderScreen, {
        props: {
          reader: () => Promise.resolve(reading),
          workspaceId: 'ws',
          itemId: 'missing',
          hrefOf: () => '/reader',
          onOpen,
        },
      });
      const back = await screen.findByTestId('reader-failed-back');
      expect(
        back.closest('.article-empty'),
        'the way back stands with what is said',
      ).not.toBeNull();
      await fireEvent.click(back);
      expect(onOpen).toHaveBeenCalledWith(undefined);
    } finally {
      if (!hadResizeObserver) globalThis.ResizeObserver = before;
    }
  });

  it('keeps focus where it was when the page of the article open is fetched', async () => {
    const hadResizeObserver = 'ResizeObserver' in globalThis;
    const before = globalThis.ResizeObserver;
    if (!hadResizeObserver) {
      globalThis.ResizeObserver = class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      };
    }
    try {
      let read = false;
      const detail = () => ({
        item: read ? item('a') : imported('a'),
        contentMarkdown: read ? 'The page.' : 'What was noted.',
        highlights: [],
      });
      const reading = api({
        item: vi.fn(() => Promise.resolve(detail())),
        snapshot: vi.fn(() => {
          const answer = read
            ? { items: [item('a')], missed: [] }
            : { items: [imported('a')], missed: [{ itemId: 'a', code: 'timeout' }] };
          return Promise.resolve(answer);
        }),
      });
      render(ReaderScreen, {
        props: {
          reader: () => Promise.resolve(reading),
          workspaceId: 'ws',
          itemId: 'a',
          hrefOf: () => '/reader',
          onOpen: vi.fn(),
        },
      });
      const fetch = await screen.findByTestId('reader-snapshot-fetch');
      fetch.focus();
      await fireEvent.click(fetch);
      await waitFor(() => {
        expect(screen.getByTestId('reader-notice').textContent).not.toBe('');
      });
      await waitFor(() => {
        expect(document.activeElement).toBe(fetch);
      });
      read = true;
      await fireEvent.click(fetch);
      await waitFor(() => {
        expect(screen.queryByTestId('reader-snapshot-fetch')).toBeNull();
      });
      await waitFor(() => {
        expect(document.activeElement?.classList.contains('reader-pane')).toBe(true);
      });
    } finally {
      if (!hadResizeObserver) globalThis.ResizeObserver = before;
    }
  });

  it('leaves focus where it was moved once another article is opened meanwhile', async () => {
    const hadResizeObserver = 'ResizeObserver' in globalThis;
    const before = globalThis.ResizeObserver;
    if (!hadResizeObserver) {
      globalThis.ResizeObserver = class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      };
    }
    try {
      let answer: () => void = () => undefined;
      const snapshot = vi.fn(
        () =>
          new Promise<ReaderSnapshots>((resolve) => {
            answer = () => {
              resolve({ items: [imported('a')], missed: [{ itemId: 'a', code: 'timeout' }] });
            };
          }),
      );
      const reading = api({
        // The article chosen next is still being opened when the page asked for comes.
        item: vi.fn((_ws: string, id: string) =>
          id === 'b'
            ? new Promise<never>(() => undefined)
            : Promise.resolve({ item: imported(id), contentMarkdown: 'Noted.', highlights: [] }),
        ),
        snapshot,
      });
      let open: (id: string) => void = () => undefined;
      render(ReaderScreenHarness, {
        props: {
          reader: () => Promise.resolve(reading),
          itemId: 'a',
          opens: (to: (id: string) => void) => {
            open = to;
          },
        },
      });
      const fetch = await screen.findByTestId('reader-snapshot-fetch');
      /** Presses "Fetch the page", lets `meanwhile` happen, then answers it. */
      const fetchMeanwhile = async (calls: number, meanwhile: () => Promise<void>) => {
        fetch.focus();
        await fireEvent.click(fetch);
        await vi.waitFor(() => {
          expect(snapshot).toHaveBeenCalledTimes(calls);
        });
        await meanwhile();
        answer();
        // The fetch is over once its button, if it is still there, may be pressed again;
        // focus moves, if at all, as soon as the article is drawn after it.
        await waitFor(() => {
          const button = screen.queryByTestId('reader-snapshot-fetch');
          expect(button?.hasAttribute('disabled') ?? false).toBe(false);
        });
        await new Promise((resolve) => setTimeout(resolve, 50));
      };
      const list = screen.getByTestId('reader-screen').querySelector<HTMLElement>('.reader-list');
      list?.setAttribute('tabindex', '-1');
      await fetchMeanwhile(1, () => {
        list?.focus();
        return Promise.resolve();
      });
      expect(document.activeElement, 'focus moved to the list stays there').toBe(list);
      // WebKit leaves focus on the page's body when a link is clicked.
      await fetchMeanwhile(2, async () => {
        open('b');
        await tick();
        fetch.blur();
      });
      expect(screen.getByTestId('reader-snapshot-fetch'), 'a is drawn while b opens').toBe(fetch);
      expect(document.activeElement, 'another article was chosen').toBe(document.body);
    } finally {
      if (!hadResizeObserver) globalThis.ResizeObserver = before;
    }
  });
});
