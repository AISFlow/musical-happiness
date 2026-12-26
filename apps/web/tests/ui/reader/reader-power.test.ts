/**
 * What the reader does beside showing an article: the minutes it takes, the jump list of its
 * headings, how far it was read, its highlights as Markdown, and the keys that go through
 * the articles.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderArticle from '$lib/features/reader/ReaderArticle.svelte';
import ReaderScreen from '$lib/features/reader/ReaderScreen.svelte';
import { neighbourAt } from '$lib/features/reader/reader-keys.ts';
import { highlightsMarkdown } from '$lib/features/reader/reader-markdown.ts';
import { minutesToRead, readingProgress } from '$lib/features/reader/reader-outline.ts';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  ReaderApi,
  ReaderHighlight,
  ReaderItem,
  ReaderItemChange,
  ReaderItemDetail,
  ReaderItemQuery,
} from '$lib/state/reader-types.ts';

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  Reflect.deleteProperty(navigator, 'clipboard');
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

function item(id: string, change: Partial<ReaderItem> = {}): ReaderItem {
  return {
    id,
    workspaceId: 'ws',
    feedId: null,
    savedBy: 'u',
    sourceKind: 'clip',
    url: `https://example.com/${id}`,
    canonicalUrl: `https://example.com/${id}`,
    title: `Title ${id}`,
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
    ...change,
  };
}

function highlight(id: string, quoteText: string, startOffset: number, note = ''): ReaderHighlight {
  return {
    id,
    itemId: 'a',
    createdBy: 'u',
    mine: true,
    quoteText,
    note,
    color: 'yellow',
    startOffset,
    endOffset: startOffset + quoteText.length,
    fsrsCardId: null,
    createdAt: 1,
    updatedAt: 1,
  };
}

/** A reader that keeps what is changed of `items`; the inbox leaves out what is archived. */
function readerOf(items: ReaderItem[], pageSize = items.length) {
  const kept = new Map(items.map((one) => [one.id, one]));
  const patchItem = vi.fn((_ws: string, id: string, change: ReaderItemChange) => {
    const next = { ...(kept.get(id) ?? item(id)), ...change };
    kept.set(id, next);
    return Promise.resolve(next);
  });
  const api = {
    feeds: () =>
      Promise.resolve({
        feeds: [],
        counts: { inboxUnread: 0, inbox: items.length, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      }),
    items: vi.fn((_ws: string, query: ReaderItemQuery) => {
      const from = query.cursor ? Number(query.cursor) : 0;
      const inbox = [...kept.values()].filter((one) => !one.isArchived);
      const end = from + pageSize;
      return Promise.resolve({
        items: inbox.slice(from, end),
        nextCursor: end < inbox.length ? String(end) : null,
      });
    }),
    item: (_ws: string, id: string) =>
      Promise.resolve({
        item: kept.get(id) ?? item(id),
        contentMarkdown: 'Body.',
        highlights: [],
      }),
    patchItem,
  } as unknown as ReaderApi;
  return { api, patchItem };
}

async function openReader(items: ReaderItem[], itemId: string | undefined, pageSize?: number) {
  Element.prototype.scrollIntoView = vi.fn();
  const { api, patchItem } = readerOf(items, pageSize);
  const reader = () => Promise.resolve(api);
  const onOpen = vi.fn<(id: string | undefined) => void>();
  const props = { reader, workspaceId: 'ws', hrefOf: () => '/reader', onOpen };
  const { rerender } = render(ReaderScreen, { ...props, itemId });
  onOpen.mockImplementation((id) => void rerender({ ...props, itemId: id }));
  await screen.findAllByTestId('reader-card');
  if (itemId) await screen.findByTestId('reader-article');
  return { onOpen, patchItem };
}

const press = (key: string, more: KeyboardEventInit = {}, on: Element = document.body) =>
  fireEvent.keyDown(on, { key, code: `Key${key.toUpperCase()}`, ...more });

describe('the minutes an article takes', () => {
  it.each([
    ['nothing', '', 1],
    ['220 words', 'word '.repeat(220), 1],
    ['221 words', 'word '.repeat(221), 2],
    ['500 letters of Hangul', '가나다라마 '.repeat(100), 1],
    ['501 letters of Hangul', `${'가나다라마 '.repeat(100)}바`, 2],
    ['1,000 Chinese characters without a space', '漢'.repeat(1000), 2],
    ['half a minute of each script', `${'word '.repeat(110)}${'가'.repeat(250)}`, 1],
    ['a little over half a minute of each', `${'word '.repeat(111)}${'가'.repeat(250)}`, 2],
  ])('reads %s', (_name, text, minutes) => {
    expect(minutesToRead(text)).toBe(minutes);
  });
});

describe('how far an article was read', () => {
  it('goes from none to all of it, and says nothing of a text shown whole', () => {
    expect(readingProgress(0, 400, 1400)).toBe(0);
    expect(readingProgress(500, 400, 1400)).toBe(0.5);
    expect(readingProgress(1200, 400, 1400)).toBe(1);
    expect(readingProgress(-20, 400, 1400)).toBe(0);
    expect(readingProgress(0, 400, 400)).toBeUndefined();
  });
});

describe('the highlights in Markdown', () => {
  it('names the article, links to it, and puts each note under its quote', () => {
    const text = highlightsMarkdown('Calm [layouts]', 'https://example.com/a_(b)', [
      { quoteText: 'First line\nsecond line', note: 'Why it *matters*' },
      { quoteText: 'Alone', note: '  ' },
    ]);
    expect(text).toBe(
      [
        '## [Calm \\[layouts\\]](https://example.com/a_%28b%29)',
        '> First line\n> second line',
        'Why it \\*matters\\*',
        '> Alone\n',
      ].join('\n\n'),
    );
  });
});

describe('the article', () => {
  function show(contentMarkdown: string, highlights: ReaderHighlight[] = []) {
    const { api } = readerOf([]);
    const store = new ReaderStore('ws', () => Promise.resolve(api));
    const detail: ReaderItemDetail = { item: item('a'), contentMarkdown, highlights };
    render(ReaderArticle, { store, detail, onBack: vi.fn() });
  }

  it('says the minutes of its own text', () => {
    show('word '.repeat(700));
    expect(screen.getByTestId('reader-meta')).toHaveTextContent(
      m.reader_reading_time({ minutes: 4 }),
    );
  });

  it('jumps to a heading from the list of two or more', async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    show('## One\n\nText.\n\n### Two\n\nMore.');
    const entries = screen.getAllByTestId('reader-outline-entry');
    expect(entries.map((entry) => entry.textContent.trim())).toEqual(['One', 'Two']);
    const second = entries[1];
    if (!second) throw new Error('no second heading');
    await fireEvent.click(second);
    expect(document.activeElement).toBe(screen.getByTestId('reader-body').querySelector('h3'));
    expect(scrolled).toHaveBeenCalledOnce();
  });

  it('has no jump list for one heading', () => {
    show('## One\n\nText.');
    expect(screen.queryByTestId('reader-outline')).toBeNull();
  });

  it('copies every highlight at one press', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    show('First here. Second there.', [
      highlight('h1', 'First here.', 0, 'A note'),
      highlight('h2', 'Second there.', 12),
    ]);
    await fireEvent.click(screen.getByTestId('reader-copy-highlights'));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledExactlyOnceWith(
        '## [Title a](https://example.com/a)\n\n> First here.\n\nA note\n\n> Second there.\n',
      );
    });
  });

  it('offers no copy without a highlight', () => {
    show('Text.');
    expect(screen.queryByTestId('reader-copy-highlights')).toBeNull();
  });
});

describe('the keys of the reader', () => {
  it('goes to the next and the previous article, and stops at either end', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    await press('k');
    expect(onOpen).not.toHaveBeenCalled();
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenLastCalledWith('b');
    });
    await press('j');
    await press('k');
    await waitFor(() => {
      expect(onOpen).toHaveBeenLastCalledWith('a');
    });
    expect(onOpen).toHaveBeenCalledTimes(2);
  });

  it('opens the first article where none is open', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], undefined);
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('a');
    });
  });

  it('reads the next page of the list at its end', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a', 1);
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('b');
    });
  });

  it('stars and archives the article open, and says so', async () => {
    const { patchItem } = await openReader([item('a'), item('b')], 'a');
    await press('s');
    expect(await screen.findByText(m.reader_notice_starred())).toBeInTheDocument();
    await press('s');
    expect(await screen.findByText(m.reader_notice_unstarred())).toBeInTheDocument();
    await press('e');
    expect(await screen.findByText(m.reader_notice_archived())).toBeInTheDocument();
    expect(patchItem.mock.calls.map(([, id, change]) => [id, change])).toEqual([
      ['a', { isStarred: true }],
      ['a', { isStarred: false }],
      ['a', { isArchived: true }],
    ]);
  });

  it('leaves a key typed into a field, held down, or pressed with a modifier alone', async () => {
    const { onOpen, patchItem } = await openReader([item('a'), item('b')], 'a');
    const fields = [
      document.createElement('input'),
      document.createElement('textarea'),
      document.createElement('select'),
    ];
    const screenOf = screen.getByTestId('reader-screen');
    screenOf.append(...fields);
    for (const field of fields) for (const key of ['j', 's', 'e']) await press(key, {}, field);
    await press('j', { ctrlKey: true });
    await press('s', { metaKey: true });
    await press('e', { altKey: true });
    await press('j', { repeat: true });
    await press('j', { isComposing: true });
    expect(onOpen).not.toHaveBeenCalled();
    expect(patchItem).not.toHaveBeenCalled();
  });

  it('leaves the keys to a dialog over the page, and to what is outside the reader', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    const outside = document.createElement('button');
    document.body.append(outside);
    await press('j', {}, outside);
    const dialog = document.createElement('div');
    dialog.setAttribute('role', 'dialog');
    document.body.append(dialog);
    await press('j');
    expect(onOpen).not.toHaveBeenCalled();
    dialog.remove();
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('b');
    });
  });

  it('goes on from where an article archived from the list stood', () => {
    const left = [item('a'), item('c')];
    expect(neighbourAt(left, 'b', 1, 1)).toBe(1);
    expect(neighbourAt(left, 'b', 1, -1)).toBe(0);
    expect(neighbourAt(left, 'b', undefined, 1)).toBe(0);
  });
});
