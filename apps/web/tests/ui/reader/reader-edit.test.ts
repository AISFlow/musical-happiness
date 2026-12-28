/**
 * Changing what is kept of a feed (its name, its folder) and of one's own highlight (its
 * note, its colour) in the reader: what is sent, what is shown after, and a refusal said
 * under the fields with what was typed still there.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderFeeds from '$lib/features/reader/ReaderFeeds.svelte';
import ReaderHighlights from '$lib/features/reader/ReaderHighlights.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type {
  HighlightColor,
  ReaderApi,
  ReaderFeed,
  ReaderHighlight,
  ReaderItemDetail,
} from '$lib/state/reader-types.ts';

afterEach(cleanup);

const feed: ReaderFeed = {
  id: 'feed-1',
  workspaceId: 'ws',
  feedUrl: 'https://example.com/feed.xml',
  siteUrl: 'https://example.com',
  title: 'Example news',
  folder: '',
  lastFetchedAt: null,
  lastError: '',
  unreadCount: 0,
  createdBy: 'u1',
  createdAt: 1,
  updatedAt: 1,
};

function highlightOf(id: string, mine: boolean): ReaderHighlight {
  return {
    id,
    itemId: 'art',
    createdBy: mine ? 'u1' : 'u2',
    mine,
    quoteText: `Passage ${id}`,
    note: 'first note',
    color: 'yellow',
    startOffset: mine ? 0 : 20,
    endOffset: mine ? 10 : 30,
    fsrsCardId: null,
    createdAt: 1,
    updatedAt: 1,
  };
}

function apiWith(overrides: Partial<ReaderApi>): ReaderApi {
  return {
    feeds: vi.fn(() =>
      Promise.resolve({
        feeds: [feed],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      }),
    ),
    ...overrides,
  } as unknown as ReaderApi;
}

const forbidden = () => new BackendError(403, { detail: 'not yours', reason: 'forbidden' });

describe('a feed of the reader', () => {
  it('is renamed and filed under a folder in its place in the list', async () => {
    let currentFeed = { ...feed };
    const feeds = vi.fn(() =>
      Promise.resolve({
        feeds: [currentFeed],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      }),
    );
    const patchFeed = vi.fn(
      (_ws: string, _id: string, patch: { title?: string; folder?: string }) => {
        currentFeed = {
          ...currentFeed,
          title: patch.title ?? currentFeed.title,
          folder: patch.folder ?? currentFeed.folder,
        };
        return Promise.resolve(currentFeed);
      },
    );
    const store = new ReaderStore('ws', () => Promise.resolve(apiWith({ feeds, patchFeed })));
    await store.loadFeeds();
    render(ReaderFeeds, { props: { store } });

    await fireEvent.click(screen.getByTestId('reader-feed-edit-open'));
    const titleInput = screen.getByTestId('reader-feed-edit-title');
    expect(document.activeElement).toBe(titleInput);
    await fireEvent.input(titleInput, {
      target: { value: '  Morning news ' },
    });
    await fireEvent.input(screen.getByTestId('reader-feed-edit-folder'), {
      target: { value: 'Daily' },
    });
    await fireEvent.submit(screen.getByTestId('reader-feed-edit'));

    expect(patchFeed).toHaveBeenCalledWith('ws', 'feed-1', {
      title: 'Morning news',
      folder: 'Daily',
    });
    await waitFor(() => {
      expect(screen.queryByTestId('reader-feed-edit')).toBeNull();
      expect(document.activeElement).toBe(screen.getByTestId('reader-feed-edit-open'));
    });
    expect(screen.getByTestId('reader-feed').textContent).toContain('Morning news');
    expect(screen.getByTestId('reader-feed').textContent).toContain('Daily');
  });

  it('cancels inline feed edit on Escape and restores focus to the edit trigger', async () => {
    const store = new ReaderStore('ws', () => Promise.resolve(apiWith({})));
    await store.loadFeeds();
    render(ReaderFeeds, { props: { store } });

    await fireEvent.click(screen.getByTestId('reader-feed-edit-open'));
    const titleInput = screen.getByTestId('reader-feed-edit-title');
    expect(document.activeElement).toBe(titleInput);

    await fireEvent.keyDown(titleInput, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('reader-feed-edit')).toBeNull();
    });
    expect(document.activeElement).toBe(screen.getByTestId('reader-feed-edit-open'));
  });

  it('keeps what was typed and says why when the change is refused', async () => {
    const patchFeed = vi.fn(() => Promise.reject(forbidden()));
    const store = new ReaderStore('ws', () => Promise.resolve(apiWith({ patchFeed })));
    await store.loadFeeds();
    render(ReaderFeeds, { props: { store } });

    await fireEvent.click(screen.getByTestId('reader-feed-edit-open'));
    const title = screen.getByTestId<HTMLInputElement>('reader-feed-edit-title');
    await fireEvent.input(title, { target: { value: 'Mine now' } });
    await fireEvent.submit(screen.getByTestId('reader-feed-edit'));

    const problem = await screen.findByTestId('reader-feed-edit-problem');
    expect(problem.textContent).toBe('Only its creator or an admin can do this.');
    expect(title.value).toBe('Mine now');
    expect(store.feeds[0]?.title).toBe('Example news');
  });

  it('sends only changed feed fields, aborts stale loadFeeds, and refreshes unread counts after editFeed commits', async () => {
    let finishStaleRead!: (value: Awaited<ReturnType<ReaderApi['feeds']>>) => void;
    let feedReadSignal: AbortSignal | undefined;
    const feeds = vi
      .fn<ReaderApi['feeds']>()
      .mockResolvedValueOnce({
        feeds: [feed],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      })
      .mockImplementationOnce(
        (_ws, signal) =>
          new Promise((resolve) => {
            feedReadSignal = signal;
            finishStaleRead = resolve;
          }),
      )
      .mockResolvedValueOnce({
        feeds: [{ ...feed, folder: 'Daily', unreadCount: 3 }],
        counts: { inboxUnread: 3, inbox: 3, starred: 0, archived: 0, total: 3 },
        feedLimit: 200,
        itemLimit: 20000,
      });
    const patchFeed = vi.fn(
      (_ws: string, _id: string, patch: { title?: string; folder?: string }) =>
        Promise.resolve({ ...feed, ...patch }),
    );
    const store = new ReaderStore('ws', () => Promise.resolve(apiWith({ feeds, patchFeed })));
    await store.loadFeeds();
    render(ReaderFeeds, { props: { store } });

    // Start a background feed refresh that will settle AFTER editFeed commits.
    const staleLoad = store.loadFeeds();

    await fireEvent.click(screen.getByTestId('reader-feed-edit-open'));
    // Change ONLY folder; unchanged title must be omitted from the PATCH payload.
    await fireEvent.input(screen.getByTestId('reader-feed-edit-folder'), {
      target: { value: 'Daily' },
    });
    await fireEvent.submit(screen.getByTestId('reader-feed-edit'));

    await waitFor(() => {
      expect(screen.queryByTestId('reader-feed-edit')).toBeNull();
    });
    expect(patchFeed).toHaveBeenCalledWith('ws', 'feed-1', { folder: 'Daily' });
    expect(feedReadSignal?.aborted).toBe(true);

    // Resolving the stale pre-mutation loadFeeds must NOT overwrite the committed folder.
    finishStaleRead({
      feeds: [feed],
      counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
      feedLimit: 200,
      itemLimit: 20000,
    });
    await staleLoad;
    await waitFor(() => {
      expect(store.counts.inboxUnread).toBe(3);
    });
    expect(store.feeds[0]?.folder).toBe('Daily');
    expect(store.feeds[0]?.unreadCount).toBe(3);
  });
});

async function opened(api: ReaderApi): Promise<{ store: ReaderStore; detail: ReaderItemDetail }> {
  const store = new ReaderStore('ws', () => Promise.resolve(api));
  await store.show('art');
  if (!store.open) throw new Error('the article did not open');
  return { store, detail: store.open };
}

const itemOf = (highlights: ReaderHighlight[]) =>
  vi.fn((): Promise<ReaderItemDetail> =>
    Promise.resolve({
      item: {
        id: 'art',
        workspaceId: 'ws',
        feedId: null,
        savedBy: 'u1',
        sourceKind: 'clip',
        url: '',
        canonicalUrl: '',
        title: 'Article',
        siteName: '',
        author: '',
        excerpt: '',
        readingMinutes: 1,
        publishedAt: null,
        isRead: true,
        isStarred: false,
        isArchived: false,
        tags: [],
        highlightCount: highlights.length,
        createdAt: 1,
        updatedAt: 1,
      },
      contentMarkdown: 'Body.',
      highlights,
    }),
  );

describe('a highlight in the reader', () => {
  it('offers its change only to the one who marked it, and keeps the new note and colour', async () => {
    const patchHighlight = vi.fn(
      (_ws: string, _place: unknown, change: { note?: string; color?: HighlightColor }) =>
        Promise.resolve({ ...highlightOf('mine', true), ...change }),
    );
    const api = apiWith({
      item: itemOf([highlightOf('mine', true), highlightOf('theirs', false)]),
      patchHighlight,
    });
    const { store, detail } = await opened(api);
    render(ReaderHighlights, { props: { store, detail } });

    expect(screen.getAllByTestId('reader-highlight-edit-open')).toHaveLength(1);
    await fireEvent.click(screen.getByTestId('reader-highlight-edit-open'));
    await fireEvent.input(screen.getByTestId('reader-highlight-edit-note'), {
      target: { value: 'second note' },
    });
    await fireEvent.click(screen.getByLabelText('Green'));
    await fireEvent.submit(screen.getByTestId('reader-highlight-edit'));

    expect(patchHighlight).toHaveBeenCalledWith(
      'ws',
      { itemId: 'art', highlightId: 'mine' },
      { note: 'second note', color: 'green' },
    );
    await waitFor(() => {
      expect(screen.queryByTestId('reader-highlight-edit')).toBeNull();
    });
    const kept = store.open?.highlights.find((one) => one.id === 'mine');
    expect(kept).toMatchObject({ note: 'second note', color: 'green' });
  });

  it('keeps the note typed and says why when the change is refused', async () => {
    const api = apiWith({
      item: itemOf([highlightOf('mine', true)]),
      patchHighlight: vi.fn(() => Promise.reject(forbidden())),
    });
    const { store, detail } = await opened(api);
    render(ReaderHighlights, { props: { store, detail } });

    await fireEvent.click(screen.getByTestId('reader-highlight-edit-open'));
    const note = screen.getByTestId<HTMLTextAreaElement>('reader-highlight-edit-note');
    await fireEvent.input(note, { target: { value: 'kept here' } });
    await fireEvent.submit(screen.getByTestId('reader-highlight-edit'));

    expect((await screen.findByTestId('reader-highlight-edit-problem')).textContent).toBe(
      'Only its creator or an admin can do this.',
    );
    expect(note.value).toBe('kept here');
  });

  it('sends only changed highlight fields when only colour is updated', async () => {
    const patchHighlight = vi.fn(
      (_ws: string, _place: unknown, change: { note?: string; color?: HighlightColor }) =>
        Promise.resolve({ ...highlightOf('mine', true), ...change }),
    );
    const api = apiWith({
      item: itemOf([highlightOf('mine', true)]),
      patchHighlight,
    });
    const { store, detail } = await opened(api);
    render(ReaderHighlights, { props: { store, detail } });

    await fireEvent.click(screen.getByTestId('reader-highlight-edit-open'));
    await fireEvent.click(screen.getByLabelText('Green'));
    await fireEvent.submit(screen.getByTestId('reader-highlight-edit'));

    await waitFor(() => {
      expect(screen.queryByTestId('reader-highlight-edit')).toBeNull();
      expect(document.activeElement).toBe(screen.getByTestId('reader-highlight-edit-open'));
    });
    expect(patchHighlight).toHaveBeenCalledWith(
      'ws',
      { itemId: 'art', highlightId: 'mine' },
      { color: 'green' },
    );
  });

  it('autofocuses the highlight note input on open, cancels on Escape, and restores trigger focus', async () => {
    const api = apiWith({ item: itemOf([highlightOf('mine', true)]) });
    const { store, detail } = await opened(api);
    render(ReaderHighlights, { props: { store, detail } });

    const trigger = screen.getByTestId('reader-highlight-edit-open');
    await fireEvent.click(trigger);
    const note = screen.getByTestId('reader-highlight-edit-note');
    expect(document.activeElement).toBe(note);

    await fireEvent.keyDown(note, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('reader-highlight-edit')).toBeNull();
    });
    expect(document.activeElement).toBe(trigger);
  });
});

describe('a highlight changed while others are narrowed', () => {
  async function shown() {
    const patchHighlight = vi.fn(
      (_ws: string, _place: unknown, change: { note?: string; color?: HighlightColor }) =>
        Promise.resolve({ ...highlightOf('mine', true), ...change }),
    );
    const green = { ...highlightOf('green', true), color: 'green' as const, startOffset: 40 };
    const { store, detail } = await opened(
      apiWith({ item: itemOf([highlightOf('mine', true), green]), patchHighlight }),
    );
    const { rerender } = render(ReaderHighlights, { props: { store, detail } });
    return {
      patchHighlight,
      /** What the screen does once the store has the change. */
      follow: () => rerender({ detail: store.open ?? detail }),
    };
  }
  const passages = () =>
    screen.queryAllByTestId('reader-highlight').map(({ dataset }) => dataset.color);
  const search = (value: string) =>
    fireEvent.input(screen.getByTestId('reader-filter-words'), { target: { value } });
  const [edit, note] = ['reader-highlight-edit-open', 'reader-highlight-edit-note'];

  it('stays with what is typed of it, and is in no file or page of those shown', async () => {
    const { patchHighlight } = await shown();
    const [first] = screen.getAllByTestId(edit);
    if (first) await fireEvent.click(first);
    await fireEvent.input(screen.getByTestId(note), { target: { value: 'typed' } });
    await search('Passage green');
    expect(passages()).toEqual(['yellow', 'green']);
    expect(screen.getByTestId(note)).toHaveValue('typed');
    await search('no such words');
    expect(passages()).toEqual(['yellow']);
    // It is there to be changed alone: narrowed, there is nothing to copy.
    expect(screen.queryByTestId('reader-copy-highlights')).toBeNull();
    await fireEvent.submit(screen.getByTestId('reader-highlight-edit'));
    expect(patchHighlight.mock.calls[0]?.[2]).toEqual({ note: 'typed' });
  });

  it('gives the focus to the search once its new colour takes it out of view', async () => {
    const { follow } = await shown();
    await fireEvent.click(screen.getByTestId('reader-filter-yellow'));
    await search('Passage');
    await fireEvent.click(screen.getByTestId(edit));
    await fireEvent.input(screen.getByTestId(note), { target: { value: 'typed' } });
    await search('first note');
    await fireEvent.submit(screen.getByTestId('reader-highlight-edit'));
    await follow();
    await waitFor(() => {
      expect(screen.queryByTestId('reader-highlight-edit')).toBeNull();
    });
    expect(passages()).toEqual([]);
    await waitFor(() => {
      expect(screen.getByTestId('reader-filter-words')).toHaveFocus();
    });
  });
});
