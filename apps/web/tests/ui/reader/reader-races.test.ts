/**
 * The reader while answers are on their way: which article a mark is for, and which one is
 * next, whatever order the server answers in.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { neighbourAt } from '$lib/features/reader/reader-keys.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  inView,
  type ReaderApi,
  type ReaderItem,
  type ReaderItemChange,
  type ReaderItemQuery,
} from '$lib/state/reader-types.ts';

import { item, showReader } from './reader-fixtures.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, 'clipboard');
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

/**
 * A server of `all`, two rows a page: the next page starts after the row the last one ended
 * with, still listed or not. A kind of request that is held is answered once it is let go.
 */
function heldServer(all: ReaderItem[]) {
  const rows = new Map(all.map((one) => [one.id, one]));
  const held = new Map<string, (() => void)[]>();
  const answer = <T>(kind: string, make: () => T): Promise<T> => {
    const waiting = held.get(kind);
    if (!waiting) return Promise.resolve(make());
    return new Promise((resolve) => {
      waiting.push(() => {
        resolve(make());
      });
    });
  };
  const rowOf = (id: string): ReaderItem => {
    const row = rows.get(id);
    if (!row) throw new Error(`no article ${id}`);
    return row;
  };
  const patchItem = vi.fn((_ws: string, id: string, change: ReaderItemChange) =>
    answer('patch', () => {
      const next = { ...rowOf(id), ...change };
      rows.set(id, next);
      return next;
    }),
  );
  const items = vi.fn((_ws: string, query: ReaderItemQuery) =>
    answer(query.cursor ? 'page' : 'list', () => {
      const ids = [...rows.keys()];
      const after = ids
        .slice(query.cursor ? ids.indexOf(query.cursor) + 1 : 0)
        .map(rowOf)
        .filter((row) => inView(row, query.view ?? 'inbox'));
      const items = after.slice(0, 2);
      return { items, nextCursor: after.length > 2 ? (items.at(-1)?.id ?? null) : null };
    }),
  );
  const api = {
    feeds: () =>
      Promise.resolve({
        feeds: [],
        counts: { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 },
        feedLimit: 200,
        itemLimit: 20000,
      }),
    items,
    item: (_ws: string, id: string) =>
      answer(`item ${id}`, () => ({
        item: rowOf(id),
        contentMarkdown: 'Body.',
        highlights: [],
      })),
    patchItem,
  } as unknown as ReaderApi;
  return {
    api,
    items,
    patchItem,
    hold: (kind: string) => held.set(kind, []),
    /** Answers what was held of `kind`, and whatever comes of it from now on. */
    letGo: async (kind: string) => {
      const waiting = held.get(kind) ?? [];
      held.delete(kind);
      expect(waiting.length, `${kind} was asked for`).toBeGreaterThan(0);
      for (const go of waiting) go();
      await settled();
    },
  };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 5));

async function open(all: ReaderItem[], itemId: string) {
  const server = heldServer(all);
  return { ...server, ...(await showReader(server.api, itemId)) };
}

const press = (key: string) =>
  fireEvent.keyDown(document.body, { key, code: `Key${key.toUpperCase()}` });
const title = () => screen.getByTestId('reader-article-title').textContent;
const patched = (patchItem: ReturnType<typeof heldServer>['patchItem']) =>
  patchItem.mock.calls.map(([, id, change]) => [id, change]);
const four = () => ['a', 'b', 'c', 'd'].map((id) => item(id));

describe('a mark', () => {
  it('is for no article while the one chosen is not the one shown', async () => {
    const { hold, letGo, go, patchItem } = await open(four(), 'a');
    hold('item b');
    go('b');
    await settled();
    expect(title()).toBe('Title a');
    for (const button of ['reader-star', 'reader-archive', 'reader-unread']) {
      expect(screen.getByTestId(button)).toHaveAttribute('aria-disabled', 'true');
      await fireEvent.click(screen.getByTestId(button));
    }
    await press('e');
    await press('s');
    await settled();
    expect(patchItem).not.toHaveBeenCalled();

    await letGo('item b');
    expect(title()).toBe('Title b');
    expect(screen.getByTestId('reader-archive')).toHaveAttribute('aria-disabled', 'false');
    await press('e');
    expect(await screen.findByText(m.reader_notice_archived())).toBeInTheDocument();
    expect(patched(patchItem)).toEqual([['b', { isArchived: true }]]);
  });

  it('is sent once however often it is asked for before it is taken', async () => {
    const { hold, letGo, patchItem } = await open(four(), 'a');
    hold('patch');
    await press('s');
    await press('s');
    await fireEvent.click(screen.getByTestId('reader-star'));
    await letGo('patch');
    expect(patched(patchItem)).toEqual([['a', { isStarred: true }]]);
    await press('s');
    await settled();
    expect(patched(patchItem).at(-1)).toEqual(['a', { isStarred: false }]);
  });

  it('may be taken while the article is being marked read', async () => {
    const unread = four().map((one) => ({ ...one, isRead: false }));
    const { hold, letGo, go, patchItem } = await open(unread, 'a');
    await settled();
    hold('patch');
    go('b');
    await settled();
    await press('e');
    await letGo('patch');
    expect(patched(patchItem)).toEqual([
      ['a', { isRead: true }],
      ['b', { isRead: true }],
      ['b', { isArchived: true }],
    ]);
  });

  it('is told of though the reader has gone on to another article', async () => {
    const { hold, letGo } = await open(four(), 'a');
    hold('patch');
    await press('e');
    await press('j');
    await waitFor(() => {
      expect(title()).toBe('Title b');
    });
    await letGo('patch');
    expect(screen.getByText(m.reader_notice_archived())).toBeInTheDocument();
  });
});

describe('the next article at the end of what is listed', () => {
  it.each([
    ['the archive, then the page', ['patch', 'page']],
    ['the page, then the archive', ['page', 'patch']],
  ])('is the first of the next page when the server answers %s', async (_name, order) => {
    const { hold, letGo, onOpen } = await open(four(), 'b');
    hold('patch');
    hold('page');
    await press('e');
    await press('j');
    await settled();
    expect(onOpen).not.toHaveBeenCalled();
    for (const kind of order) await letGo(kind);
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('c');
    });
  });

  it('is the first of the next page after the archive is done', async () => {
    const { onOpen } = await open(four(), 'b');
    await press('e');
    await screen.findByText(m.reader_notice_archived());
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('c');
    });
  });

  it('is not opened once another list was chosen', async () => {
    const all = [...four(), item('x', { isArchived: true })];
    const { hold, letGo, onOpen } = await open(all, 'b');
    hold('page');
    await press('j');
    await fireEvent.click(screen.getByTestId('reader-view-archive'));
    await settled();
    await letGo('page');
    expect(onOpen).not.toHaveBeenCalled();
  });

  it('is not opened once another article was chosen', async () => {
    const { hold, letGo, onOpen, go } = await open(four(), 'b');
    hold('page');
    await press('j');
    go('a');
    await settled();
    await letGo('page');
    expect(onOpen).not.toHaveBeenCalled();
    expect(title()).toBe('Title a');
  });
});

describe('the next article of a list narrowed', () => {
  const many = (change: Partial<Record<string, Partial<ReaderItem>>> = {}) =>
    Array.from('abcdefghijklmnop', (id) => item(id, change[id]));
  const marked = { highlightCount: 1 };
  const search = (value: string) =>
    fireEvent.input(screen.getByTestId('reader-search'), { target: { value } });

  it('is looked for in three pages a press, and none found is said', async () => {
    const { items, onOpen } = await open(many({ a: marked, p: marked }), 'a');
    await fireEvent.click(screen.getByTestId('reader-with-highlights'));
    await press('j');
    const said = m.reader_step_none({ more: m.reader_list_more() });
    expect(await screen.findByText(said)).toBeInTheDocument();
    await settled();
    expect(items).toHaveBeenCalledTimes(1 + 3);
    expect(onOpen).not.toHaveBeenCalled();
    // Pressed again it goes on from there; the seventh page after the first has it.
    await press('j');
    await waitFor(() => {
      expect(items).toHaveBeenCalledTimes(1 + 6);
    });
    await settled();
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('p');
    });
  });

  it.each([
    ['with highlights or not', () => fireEvent.click(screen.getByTestId('reader-with-highlights'))],
    ['by other words', () => search('Title')],
  ])('is not opened once it is narrowed otherwise, %s', async (_name, change) => {
    const { items, hold, letGo, onOpen } = await open(many({ a: marked, d: marked }), 'a');
    await fireEvent.click(screen.getByTestId('reader-with-highlights'));
    hold('page');
    await press('j');
    await settled();
    await change();
    await letGo('page');
    expect(onOpen).not.toHaveBeenCalled();
    expect(items).toHaveBeenCalledTimes(2);
  });

  it('is the one after the article archived, though the words leave others out', async () => {
    const all = [
      item('a', { author: 'Kim' }),
      item('b', { author: 'Lee' }),
      item('c', { author: 'Kim' }),
      item('d', { author: 'Kim' }),
    ];
    const { onOpen } = await open(all, 'a');
    await fireEvent.click(screen.getByTestId('reader-list-more'));
    await settled();
    await search('kim');
    await press('e');
    await screen.findByText(m.reader_notice_archived());
    // Narrowed to every article again, the next is the one the words had left out.
    await search('');
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('b');
    });
  });
});

describe('the next article in another list', () => {
  it('is none while that list is read, though the rows of the last one are still shown', async () => {
    const all = [item('a'), item('b'), item('x', { isArchived: true })];
    const { hold, letGo, onOpen } = await open(all, 'a');
    hold('list');
    await fireEvent.click(screen.getByTestId('reader-view-archive'));
    await press('j');
    await settled();
    expect(onOpen).not.toHaveBeenCalled();
    await letGo('list');
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('x');
    });
  });

  it('is its first, not the one after where the article open stood in the last list', async () => {
    const all = [item('s', { isStarred: true }), item('a'), item('t', { isStarred: true })];
    const { onOpen } = await open(all, 'a');
    await fireEvent.click(screen.getByTestId('reader-view-starred'));
    await settled();
    expect(screen.getAllByTestId('reader-card')).toHaveLength(2);
    await press('j');
    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledExactlyOnceWith('s');
    });
  });
});

describe('the place of an article that left its list', () => {
  const rows = (ids: string) => Array.from(ids, (id) => ({ id }));

  it.each([
    ['still there', 'abc', 'abc', 2, 0],
    ['gone', 'ac', 'abc', 1, 0],
    ['gone with those before it', 'c', 'abc', 0, -1],
    ['gone with those after it', 'a', 'abc', 1, 0],
    ['gone, new ones on top', 'xyac', 'abc', 3, 2],
    ['gone, a page read since', 'acd', 'ab', 1, 0],
  ])('%s: from %s, once %s', (_name, now, stood, next, previous) => {
    expect(neighbourAt(rows(now), 'b', rows(stood), 1)).toBe(next);
    expect(neighbourAt(rows(now), 'b', rows(stood), -1)).toBe(previous);
  });

  it('is before the first where nothing is known of it', () => {
    expect(neighbourAt(rows('ac'), 'b', undefined, 1)).toBe(0);
    expect(neighbourAt(rows('ac'), 'b', undefined, -1)).toBe(-1);
    expect(neighbourAt(rows('ac'), undefined, undefined, 1)).toBe(0);
  });
});

describe('the bar of what was read', () => {
  /** The pane of the article open, 400 pixels of a text that ends at `endOf`. */
  function paneOf(endOf: () => number): HTMLElement {
    const pane = screen.getByTestId('reader-article').closest<HTMLElement>('.reader-pane');
    if (!pane) throw new Error('no pane');
    Object.defineProperty(pane, 'clientHeight', { value: 400 });
    vi.spyOn(pane, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 600, 400));
    vi.spyOn(screen.getByTestId('reader-body'), 'getBoundingClientRect').mockImplementation(
      () => new DOMRect(0, 0, 600, endOf() - pane.scrollTop),
    );
    return pane;
  }

  it('is where it was read to since, though what was kept of it is answered later', async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    let kept: (at: number) => void = () => undefined;
    const server = heldServer(four());
    const highlight = { id: 'h', quoteText: 'Body.', note: '', color: 'yellow', startOffset: 0 };
    Object.assign(server.api, {
      item: () =>
        Promise.resolve({ item: item('a'), contentMarkdown: 'Body.', highlights: [highlight] }),
      progress: () =>
        new Promise((resolve) => {
          kept = resolve;
        }),
      keepProgress: vi.fn(() => Promise.resolve()),
    });
    await showReader(server.api, 'a');
    const pane = paneOf(() => 1400);
    vi.useFakeTimers();
    pane.scrollTop = 500;
    await fireEvent.scroll(pane);
    await vi.advanceTimersByTimeAsync(1500);
    vi.useRealTimers();
    kept(0.2);
    await settled();
    expect(pane.scrollTop).toBe(500);
    await fireEvent.click(screen.getByTestId('reader-copy-highlights'));
    expect(writeText.mock.calls[0]?.[0]).toContain(`${m.reader_digest_read()}: 50%`);
  });

  it('follows what is unfolded over the text, without a scroll', async () => {
    const watched = new Map<Element, () => void>();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        readonly #told: () => void;
        constructor(told: () => void) {
          this.#told = told;
        }
        observe(node: Element): void {
          watched.set(node, this.#told);
        }
        unobserve(): void {
          /* nothing to give up */
        }
        disconnect(): void {
          /* nothing to give up */
        }
      },
    );
    await open(four(), 'a');
    let end = 1400;
    const pane = paneOf(() => end);
    pane.scrollTop = 500;
    const bar = () => screen.getByTestId('reader-progress').querySelector<HTMLElement>('span');
    await fireEvent.scroll(pane);
    expect(bar()?.style.transform).toBe('scaleX(0.5)');
    end = 2400;
    watched.get(screen.getByTestId('reader-article'))?.();
    await waitFor(() => {
      expect(bar()?.style.transform).toBe('scaleX(0.25)');
    });
  });
});
