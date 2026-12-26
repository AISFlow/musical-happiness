/**
 * What the reader does beside showing an article: the minutes it takes, the jump list of its
 * headings, how far it was read, its highlights as Markdown, and the keys that go through
 * the articles.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderArticle from '$lib/features/reader/ReaderArticle.svelte';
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

import { item, showReader } from './reader-fixtures.ts';
import { overlay } from '../layout/overlay-host.svelte.ts';

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  Reflect.deleteProperty(navigator, 'clipboard');
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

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
  const { api, patchItem } = readerOf(items, pageSize);
  const { onOpen } = await showReader(api, itemId);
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

  it.each([
    ['- item', '\\- item'],
    ['+ item', '\\+ item'],
    ['# heading', '\\# heading'],
    ['> quote', '\\> quote'],
    ['1. first', '1\\. first'],
    ['12) twelfth', '12\\) twelfth'],
    ['Title\n===', 'Title\n\\==='],
    ['Title\n---', 'Title\n\\---'],
    ['    code', 'code'],
    ['  * item', '\\* item'],
    ['1.5 million - and #1 + more', '1.5 million - and #1 + more'],
  ])('keeps %j the text it is, in a quote and in a note', (text, escaped) => {
    const [, quote, note] = highlightsMarkdown('T', 'https://x.test', [
      { quoteText: text, note: `n\n${text}` },
    ])
      .trimEnd()
      .split('\n\n');
    expect(quote).toBe(
      escaped
        .split('\n')
        .map((line) => `> ${line}`)
        .join('\n'),
    );
    expect(note).toBe(`n\n${escaped}`);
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

  it('lists every level a heading is drawn with, each under the highest there is', () => {
    show('### One\n\nText.\n\n#### Two\n\nMore.\n\n###### Three\n\nEnd.');
    const entries = screen.getAllByTestId('reader-outline-entry');
    expect(
      entries.map((entry) => [
        entry.textContent.trim(),
        entry.closest('li')?.style.getPropertyValue('--under'),
      ]),
    ).toEqual([
      ['One', '0'],
      ['Two', '1'],
      ['Three', '1'],
    ]);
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

  it('leaves a key typed into a field alone', async () => {
    const { onOpen, patchItem } = await openReader([item('a'), item('b')], 'a');
    const fields = ['input', 'textarea', 'select'].map((tag) => document.createElement(tag));
    document.body.append(...fields);
    for (const field of fields) for (const key of ['j', 's', 'e']) await press(key, {}, field);
    expect(onOpen).not.toHaveBeenCalled();
    expect(patchItem).not.toHaveBeenCalled();
  });

  it.each<[string, KeyboardEventInit]>([
    ['with Control', { ctrlKey: true }],
    ['with Command', { metaKey: true }],
    ['with Alt', { altKey: true }],
    ['with Shift', { shiftKey: true }],
    ['held down', { repeat: true }],
    ['while a syllable is composed', { isComposing: true }],
  ])('leaves a key pressed %s alone', async (_name, more) => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    await press('j', more);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it('leaves a key alone that what has the focus took', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    const button = document.createElement('button');
    button.addEventListener('keydown', (event) => {
      event.preventDefault();
    });
    document.body.append(button);
    await press('j', {}, button);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it.each(['dialog', 'alertdialog', 'menu', 'listbox'])(
    'works from the sidebar link that opened the reader, but not under an open %s',
    async (role) => {
      const { onOpen } = await openReader([item('a'), item('b')], 'a');
      const link = document.createElement('a');
      const over = document.createElement('div');
      over.setAttribute('role', role);
      document.body.append(link, over);
      await press('j', {}, link);
      expect(onOpen).not.toHaveBeenCalled();
      // One that has closed may stay in the page.
      over.dataset.state = 'closed';
      await press('j', {}, link);
      await waitFor(() => {
        expect(onOpen).toHaveBeenCalledExactlyOnceWith('b');
      });
    },
  );

  it('leaves the keys to a drawer that the back button closes', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    const drawer = overlay();
    drawer.open = true;
    flushSync();
    await press('j');
    expect(onOpen).not.toHaveBeenCalled();
    drawer.destroy();
  });

  it('is the same key on the layout of Hangul', async () => {
    const { onOpen } = await openReader([item('a'), item('b')], 'a');
    await press('ㅓ', { code: 'KeyJ' });
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('b');
    });
  });
});
