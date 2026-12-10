import { describe, expect, it, vi } from 'vitest';

import { authorsLine, citationByline } from '../../src/lib/features/library/citation-byline.ts';
import {
  formatAuthors,
  pieceLabel,
  searchHitKey,
  sliceHighlightedSnippet,
} from '../../src/lib/features/library/snippet.ts';
import type {
  LibraryApi,
  LibraryItemDetailView,
  PaperPagesResponse,
  PaperSearchHit,
} from '../../src/lib/state/library-types.ts';
import { LibraryStore, nextPageFrom } from '../../src/lib/state/library.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';

describe('pieceLabel', () => {
  it('names a piece as the server read the file, whatever the file is called', () => {
    expect(pieceLabel('passage', 3)).toBe('§3');
    expect(pieceLabel('page', 3)).toBe('p.3');
    expect(pieceLabel(null, 3)).toBe('p.3');
    expect(pieceLabel(undefined, 3)).toBe('p.3');
  });
});

describe('the byline of a citation', () => {
  const people = [
    { family: 'Vaswani', given: 'Ashish' },
    { literal: 'Google Brain' },
    { given: 'Noam' },
    { family: 'Parmar' },
    {},
  ];
  it('lists the authors as the library does', () => {
    for (const authors of [people, [], null, undefined]) {
      expect(authorsLine(authors)).toBe(formatAuthors(authors));
    }
  });
  it('adds the year and the venue it has', () => {
    expect(citationByline({ authors: people.slice(0, 1), year: 2017, venue: 'NeurIPS' })).toBe(
      'Vaswani, Ashish · 2017 · NeurIPS',
    );
    expect(citationByline({ authors: [], year: null, venue: null })).toBe('');
  });
});

describe('sliceHighlightedSnippet', () => {
  it('slices multibyte Korean NFC snippets by Unicode code-point offsets without HTML', () => {
    const snippet = '비공개 협력사는 양자컴퓨팅 보고서를 작성했습니다.';
    const parts = sliceHighlightedSnippet(snippet, [
      { start: 0, end: 3 },
      { start: 9, end: 14 },
    ]);
    expect(parts.map(({ text, highlighted }) => [text, highlighted])).toEqual([
      ['비공개', true],
      [' 협력사는 ', false],
      ['양자컴퓨팅', true],
      [' 보고서를 작성했습니다.', false],
    ]);
  });

  it('normalizes unsorted, overlapping, and out-of-bounds highlight spans safely', () => {
    const parts = sliceHighlightedSnippet('<script>abc</script>', [
      { start: 8, end: 11 },
      { start: 1, end: 10 },
      { start: 50, end: 60 },
    ]);
    expect(parts.map((p) => p.text).join('')).toBe('<script>abc</script>');
    expect(parts.some((p) => p.highlighted && p.text.includes('script'))).toBe(true);
  });

  it('returns an empty list for empty snippets', () => {
    expect(sliceHighlightedSnippet('', [{ start: 0, end: 2 }])).toEqual([]);
  });
});

describe('formatAuthors', () => {
  it('formats family/given and institutional literal authors cleanly', () => {
    expect(
      formatAuthors([
        { family: 'Vaswani', given: 'Ashish' },
        { literal: 'Google Brain' },
        { family: 'Kim' },
      ]),
    ).toBe('Vaswani, Ashish; Google Brain; Kim');
  });
});

describe('searchHitKey', () => {
  it('assigns distinct keys when a paper returns both a page-1 hit and a metadata hit (P2-1)', () => {
    const baseHit: PaperSearchHit = {
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'ABCD2345',
      davNodeId: 'node-1',
      visibility: 'owner',
      title: 'Attention Is All You Need',
      authors: null,
      year: 2017,
      doi: null,
      venue: null,
      citekey: null,
      pageNumber: 1,
      snippet: 'page 1 snippet',
      highlights: [],
      score: 2.0,
      canOpenFile: true,
    };
    const metaHit: PaperSearchHit = { ...baseHit, pageNumber: null, snippet: 'title hit' };
    const k0 = searchHitKey(baseHit, 0);
    const k1 = searchHitKey(metaHit, 1);
    const k2 = searchHitKey({ ...baseHit, pageNumber: 1 }, 1);
    expect(new Set([k0, k1, k2]).size).toBe(3);
  });
});

function stubDetail(itemKey: string, pageCount: number): LibraryItemDetailView {
  return {
    item: {
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey,
      visibility: 'owner',
      workspaceId: null,
      title: `Paper ${itemKey}`,
      authors: null,
      year: 2026,
      doi: null,
      venue: null,
      citekey: null,
      davNodeId: pageCount > 0 ? `dav-${itemKey}` : null,
      fileName: pageCount > 0 ? `${itemKey}.pdf` : null,
      ingestStatus: pageCount > 0 ? 'done' : 'none',
      skipReason: null,
      pageCount,
      isOwner: true,
      canOpenFile: pageCount > 0,
      backlinkCount: 0,
      createdAt: 0,
      updatedAt: 0,
    },
    backlinks: [],
  };
}

describe('LibraryStore concurrency and lifecycle guards (P1-3, P2-9)', () => {
  it('aborts stale in-flight loadPages when switching to a metadata-only paper', async () => {
    let resolveSlowPages!: (value: PaperPagesResponse) => void;
    let capturedSignal: AbortSignal | undefined;
    const api = {
      getItemDetail: vi.fn(async (_ws: string, key: string) =>
        key === 'AAA23456' ? stubDetail('AAA23456', 2) : stubDetail('BBB23456', 0),
      ),
      readPages: vi.fn(
        (_ws: string, _q: unknown, signal?: AbortSignal) =>
          new Promise<PaperPagesResponse>((resolve) => {
            capturedSignal = signal;
            resolveSlowPages = resolve;
          }),
      ),
    } as unknown as LibraryApi;

    const store = new LibraryStore('ws-1', async () => api);
    await store.openSelection({
      kind: 'item',
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'AAA23456',
      davNodeId: 'dav-AAA23456',
    });
    expect(store.pagesStatus).toBe('loading');

    await store.openSelection({
      kind: 'item',
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'BBB23456',
      davNodeId: null,
    });
    expect(capturedSignal?.aborted).toBe(true);
    expect(store.pagesStatus).toBe('idle');
    expect(store.pages).toBeUndefined();

    // Even if the slow response resolves after switching, it must NOT overwrite paper B.
    resolveSlowPages({
      davNodeId: 'dav-AAA23456',
      totalPages: 2,
      truncated: false,
      pages: [{ pageNumber: 1, text: 'Paper A stale page' }],
      backlinks: [],
    });
    await Promise.resolve();
    expect(store.pages).toBeUndefined();
    expect(store.pagesStatus).toBe('idle');
  });

  it('captures pagesError when readPages fails and ignores post-dispose mutations', async () => {
    const api = {
      getItemDetail: vi.fn(async () => stubDetail('CCC23456', 3)),
      readPages: vi.fn(async () => {
        throw new Error('server exploded');
      }),
      batchUpdateVisibility: vi.fn(async () => ({ updated: 1, rekeyed: [] })),
      listItems: vi.fn(async () => ({ items: [], total: 0 })),
    } as unknown as LibraryApi;

    const store = new LibraryStore('ws-1', async () => api);
    await store.openSelection({
      kind: 'item',
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'CCC23456',
      davNodeId: 'dav-CCC23456',
    });
    await vi.waitFor(() => {
      expect(store.pagesStatus).toBe('failed');
    });
    // Said in the reader's words: what the failure said is for the log.
    expect(store.pagesError).toBe(m.library_action_failed());

    store.dispose();
    const ok = await store.setVisibility(stubDetail('CCC23456', 3).item, 'workspace');
    expect(ok).toBe(false);
    expect(store.busy).toBe(false);
  });
});

describe('the page reader past a window the server cut at 32 KiB', () => {
  const page = (pageNumber: number): { pageNumber: number; text: string } => ({
    pageNumber,
    text: '한국어 본문',
  });

  it('starts the next window at the page the cut stopped in, or after a lone cut page', () => {
    const whole = { pages: [1, 2, 3, 4, 5].map(page), truncated: false };
    expect(nextPageFrom(1, whole)).toBe(6);
    expect(nextPageFrom(1, { pages: [1, 2, 3].map(page), truncated: true })).toBe(3);
    expect(nextPageFrom(7, { pages: [page(7)], truncated: true })).toBe(8);
    expect(nextPageFrom(7, { pages: [], truncated: true })).toBe(12);
  });

  it('asks for the pages from the one the cut stopped in, where a whole window on skipped them', async () => {
    const readPages = vi.fn(
      async (_ws: string, query: { fromPage: number }): Promise<PaperPagesResponse> => ({
        davNodeId: 'dav-DDD23456',
        totalPages: 12,
        truncated: query.fromPage === 1,
        pages: (query.fromPage === 1 ? [1, 2, 3] : [3, 4, 5, 6, 7]).map(page),
        backlinks: [],
      }),
    );
    const api = {
      getItemDetail: vi.fn(async () => stubDetail('DDD23456', 12)),
      readPages,
    } as unknown as LibraryApi;
    const store = new LibraryStore('ws-1', async () => api);
    await store.openSelection({
      kind: 'item',
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'DDD23456',
      davNodeId: 'dav-DDD23456',
    });
    await vi.waitFor(() => {
      expect(store.pagesStatus).toBe('ready');
    });
    expect(store.nextPageFrom).toBe(3);
    await store.loadPages(store.nextPageFrom);
    expect(readPages).toHaveBeenLastCalledWith(
      'ws-1',
      expect.objectContaining({ fromPage: 3, toPage: 7 }),
      expect.anything(),
    );
    expect(store.nextPageFrom).toBe(8);
  });
});
