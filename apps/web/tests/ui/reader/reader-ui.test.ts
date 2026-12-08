/**
 * Component regression tests for Reader UI reactivity, selection lifecycle, search
 * filter sync, inline sheet error reporting, item deletion, and clipboard fallback.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderArticle from '$lib/features/reader/ReaderArticle.svelte';
import ReaderFeeds from '$lib/features/reader/ReaderFeeds.svelte';
import ReaderHighlights from '$lib/features/reader/ReaderHighlights.svelte';
import ReaderList from '$lib/features/reader/ReaderList.svelte';
import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type {
  ReaderApi,
  ReaderHighlight,
  ReaderItem,
  ReaderItemChange,
  ReaderItemDetail,
} from '$lib/state/reader-types.ts';

afterEach(cleanup);

function makeItem(id: string, overrides: Partial<ReaderItem> = {}): ReaderItem {
  return {
    id,
    workspaceId: 'ws',
    feedId: null,
    savedBy: 'u1',
    sourceKind: 'clip',
    url: `https://example.com/${id}`,
    canonicalUrl: `https://example.com/${id}`,
    title: `Title ${id}`,
    siteName: 'Example',
    author: 'Author',
    excerpt: 'Summary',
    readingMinutes: 2,
    publishedAt: null,
    isRead: false,
    isStarred: false,
    isArchived: false,
    tags: [],
    highlightCount: 0,
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  };
}

function makeHighlight(id: string, itemId: string): ReaderHighlight {
  return {
    id,
    itemId,
    createdBy: 'u1',
    mine: true,
    quoteText: 'First paragraph',
    note: 'note',
    color: 'yellow',
    startOffset: 0,
    endOffset: 15,
    fsrsCardId: null,
    createdAt: 1,
    updatedAt: 1,
  };
}

function stubApi(overrides: Partial<ReaderApi> = {}): ReaderApi {
  return {
    feeds: vi.fn(() =>
      Promise.resolve({
        feeds: [],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      }),
    ),
    items: vi.fn(() => Promise.resolve({ items: [], nextCursor: null })),
    item: vi.fn((_ws: string, id: string) =>
      Promise.resolve({ item: makeItem(id), contentMarkdown: 'Body text.', highlights: [] }),
    ),
    patchItem: vi.fn((_ws: string, id: string, patch: ReaderItemChange) =>
      Promise.resolve(makeItem(id, patch)),
    ),
    deleteItem: vi.fn(() => Promise.resolve()),
    subscribe: vi.fn(() =>
      Promise.reject(new BackendError(400, { detail: 'refused', reason: 'reader_url_refused' })),
    ),
    ...overrides,
  } as unknown as ReaderApi;
}

describe('Reader UI component regressions', () => {
  it('preserves article DOM nodes and FSRS anchor rings across item metadata updates', async () => {
    const api = stubApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const hl = makeHighlight('h1', 'art-1');
    const detail: ReaderItemDetail = {
      item: makeItem('art-1', { isRead: false }),
      contentMarkdown: 'First paragraph of text.\n\nSecond paragraph.',
      highlights: [hl],
    };
    const { rerender } = render(ReaderArticle, {
      props: { store, detail, onBack: vi.fn() },
    });

    const body = screen.getByTestId('reader-body');
    const mark = body.querySelector<HTMLElement>('#hl-h1');
    const firstParagraph = body.querySelector('p');
    expect(mark).not.toBeNull();
    if (!mark) throw new Error('missing mark');
    mark.dataset.fsrsAnchorHit = 'true';

    // Simulate automatic isRead: true PATCH replacing detail.item while content/highlights stay identical.
    await rerender({
      store,
      detail: { ...detail, item: { ...detail.item, isRead: true, isStarred: true } },
      onBack: vi.fn(),
    });
    flushSync();

    expect(body.querySelector('p')).toBe(firstParagraph);
    expect(body.querySelector<HTMLElement>('#hl-h1')).toBe(mark);
    expect(mark.dataset.fsrsAnchorHit).toBe('true');
  });

  it('clears floating highlight trigger when selection collapses via keyboard or outside click', async () => {
    const api = stubApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const detail: ReaderItemDetail = {
      item: makeItem('art-2'),
      contentMarkdown: 'Select these words in the article.',
      highlights: [],
    };
    render(ReaderArticle, { props: { store, detail, onBack: vi.fn() } });

    const textNode = screen.getByTestId('reader-body').querySelector('p')?.firstChild;
    if (!textNode) throw new Error('missing text node');
    const range = document.createRange();
    range.setStart(textNode, 0);
    range.setEnd(textNode, 12);
    range.getBoundingClientRect = () => ({
      top: 10,
      bottom: 30,
      left: 10,
      right: 110,
      width: 100,
      height: 20,
      x: 10,
      y: 10,
      toJSON: () => ({}),
    });
    const sel = document.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
    document.dispatchEvent(new Event('selectionchange'));
    flushSync();

    expect(screen.getByTestId('reader-highlight-open')).toBeInTheDocument();

    // Collapse selection (e.g. pressing ArrowRight or clicking outside .doc).
    sel?.removeAllRanges();
    document.dispatchEvent(new Event('selectionchange'));
    flushSync();

    expect(screen.queryByTestId('reader-highlight-open')).toBeNull();
  });

  it('syncs ReaderList search box on view switch and re-queries when cleared', async () => {
    const api = stubApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    render(ReaderList, {
      props: {
        store,
        openId: undefined,
        hrefOf: (id) => `/reader?item=${id}`,
        onOpen: vi.fn(),
      },
    });

    const input = screen.getByTestId<HTMLInputElement>('reader-search');
    const form = input.form;
    if (!form) throw new Error('missing form');
    await fireEvent.input(input, { target: { value: 'rust' } });
    await fireEvent.submit(form);
    expect(store.filter.q).toBe('rust');
    expect(input.value).toBe('rust');

    // Switching to Inbox clears filter.q and must also clear the input text.
    await store.list({ view: 'inbox' });
    flushSync();
    expect(input.value).toBe('');

    // Searching again and clearing the input to empty immediately re-queries without q.
    await fireEvent.input(input, { target: { value: 'svelte' } });
    await fireEvent.submit(form);
    expect(store.filter.q).toBe('svelte');
    await fireEvent.input(input, { target: { value: '' } });
    expect(store.filter.q).toBeUndefined();
  });

  it('renders inline alert in ReaderFeeds on failure and portals ReaderScreen notice to body', async () => {
    const api = stubApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    render(ReaderFeeds, { props: { store } });

    await fireEvent.click(screen.getByTestId('reader-subscribe'));
    await fireEvent.input(screen.getByTestId('reader-subscribe-url'), {
      target: { value: 'https://127.0.0.1/feed' },
    });
    await fireEvent.submit(screen.getByTestId('reader-subscribe-form'));

    const alert = await screen.findByTestId('reader-feeds-problem');
    expect(alert).toHaveAttribute('role', 'alert');
    expect(alert.textContent).not.toBe('');

    cleanup();
    const hadResizeObserver = 'ResizeObserver' in globalThis;
    const prevResizeObserver = globalThis.ResizeObserver;
    if (!hadResizeObserver) {
      globalThis.ResizeObserver = class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      };
    }
    try {
      const { container } = render(ReaderScreen, {
        props: {
          reader: () => Promise.resolve(api),
          workspaceId: 'ws',
          itemId: undefined,
          hrefOf: () => '/reader',
          onOpen: vi.fn(),
        },
      });
      const notice = screen.getByTestId('reader-notice');
      expect(notice.parentElement).toBe(document.body);
      expect(container.contains(notice)).toBe(false);
    } finally {
      if (!hadResizeObserver) {
        globalThis.ResizeObserver = prevResizeObserver;
      }
    }
  });

  it('deletes an open article via ConfirmDialog and shows concise clipboard error on copy failure', async () => {
    const deleteItem = vi.fn(() => Promise.resolve());
    const api = stubApi({ deleteItem });
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const onBack = vi.fn();
    const hl = makeHighlight('h2', 'art-3');
    const detail: ReaderItemDetail = {
      item: makeItem('art-3'),
      contentMarkdown: 'First paragraph content.',
      highlights: [hl],
    };
    store.items = [detail.item];
    store.open = detail;

    render(ReaderArticle, { props: { store, detail, onBack } });
    await fireEvent.click(screen.getByTestId('reader-delete'));
    const dialog = await screen.findByTestId('confirm-dialog');
    const confirmBtn = dialog.querySelectorAll('button')[1];
    if (!confirmBtn) throw new Error('missing confirm button');
    await fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(deleteItem).toHaveBeenCalledWith('ws', 'art-3');
      expect(onBack).toHaveBeenCalledOnce();
    });

    cleanup();
    const writeText = vi.fn(() => Promise.reject(new Error('denied')));
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });
    render(ReaderHighlights, { props: { store, detail } });
    await fireEvent.click(screen.getByTestId('reader-copy-quote'));
    await waitFor(() => {
      expect(store.notice).not.toBe('');
      expect(store.notice).not.toContain('First paragraph');
    });
  });

  it('keeps highlight trigger alive across touch selection collapse and resets popoverOpen on doc press', async () => {
    const api = stubApi();
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const detail: ReaderItemDetail = {
      item: makeItem('art-touch'),
      contentMarkdown: 'Select these words in the article.',
      highlights: [],
    };
    render(ReaderArticle, { props: { store, detail, onBack: vi.fn() } });

    const selectPassage = (): Selection | null => {
      const textNode = screen.getByTestId('reader-body').querySelector('p')?.firstChild;
      if (!textNode) throw new Error('missing text node');
      const range = document.createRange();
      range.setStart(textNode, 0);
      range.setEnd(textNode, 12);
      range.getBoundingClientRect = () => ({
        top: 10,
        bottom: 30,
        left: 10,
        right: 110,
        width: 100,
        height: 20,
        x: 10,
        y: 10,
        toJSON: () => ({}),
      });
      const sel = document.getSelection();
      sel?.removeAllRanges();
      sel?.addRange(range);
      document.dispatchEvent(new Event('selectionchange'));
      flushSync();
      return sel;
    };

    const sel = selectPassage();
    const openBtn = screen.getByTestId('reader-highlight-open');
    await fireEvent.pointerDown(openBtn, { pointerType: 'touch' });
    sel?.removeAllRanges();
    document.dispatchEvent(new Event('selectionchange'));
    flushSync();
    expect(screen.getByTestId('reader-highlight-open')).toBeInTheDocument();

    await fireEvent.pointerUp(window, { pointerType: 'touch' });
    await fireEvent.click(openBtn);
    expect(await screen.findByTestId('reader-highlight-panel')).toBeInTheDocument();

    // Pressing in .doc dismisses passage AND resets popoverOpen so next selection stays closed.
    await fireEvent.pointerDown(screen.getByTestId('reader-body'), { pointerType: 'touch' });
    flushSync();
    expect(screen.queryByTestId('reader-highlight-open')).toBeNull();

    selectPassage();
    expect(screen.getByTestId('reader-highlight-open')).toBeInTheDocument();
    expect(screen.queryByTestId('reader-highlight-panel')).toBeNull();

    // Keyboard focus on the trigger holds it through WebKit selection collapse until focus leaves.
    const nextBtn = screen.getByTestId('reader-highlight-open');
    nextBtn.focus();
    sel?.removeAllRanges();
    document.dispatchEvent(new Event('selectionchange'));
    flushSync();
    expect(screen.getByTestId('reader-highlight-open')).toBeInTheDocument();

    nextBtn.blur();
    await fireEvent.focusOut(nextBtn);
    await Promise.resolve();
    flushSync();
    expect(screen.queryByTestId('reader-highlight-open')).toBeNull();
  });

  it('does not call onBack when user switches to another article while delete is in flight', async () => {
    let finishDelete!: () => void;
    const deleteItem = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finishDelete = resolve;
        }),
    );
    const api = stubApi({ deleteItem });
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const onBack = vi.fn();
    const detail: ReaderItemDetail = {
      item: makeItem('art-del'),
      contentMarkdown: 'Article to delete.',
      highlights: [],
    };
    const other: ReaderItemDetail = {
      item: makeItem('art-next'),
      contentMarkdown: 'Newly opened article.',
      highlights: [],
    };
    store.items = [detail.item, other.item];
    store.open = detail;

    render(ReaderArticle, { props: { store, detail, onBack } });
    await fireEvent.click(screen.getByTestId('reader-delete'));
    const dialog = await screen.findByTestId('confirm-dialog');
    const confirmBtn = dialog.querySelectorAll('button')[1];
    if (!confirmBtn) throw new Error('missing confirm button');
    await fireEvent.click(confirmBtn);

    // User switches to another article before DELETE settles.
    store.open = other;
    finishDelete();
    await waitFor(() => {
      expect(deleteItem).toHaveBeenCalledWith('ws', 'art-del');
    });
    expect(store.open.item.id).toBe('art-next');
    expect(onBack).not.toHaveBeenCalled();
  });
});
