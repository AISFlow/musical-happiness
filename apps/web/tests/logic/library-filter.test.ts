/** Which papers of the library a filter leaves, and the order of each sort. */
import { describe, expect, it } from 'vitest';

import {
  joined,
  listedPapers,
  NO_FILTER,
  paperKey,
  yearsDiffer,
  yearsOf,
  type PaperFilter,
  type PaperSort,
} from '$lib/features/library/library-filter.ts';
import type { LibraryItemView } from '$lib/state/library-types.ts';

const paper = (itemKey: string, over: Partial<LibraryItemView> = {}): LibraryItemView => ({
  ownerId: 'owner',
  libraryId: 'library',
  itemKey,
  visibility: 'owner',
  isOwner: true,
  canOpenFile: false,
  pageCount: 0,
  ingestStatus: 'none',
  backlinkCount: 0,
  createdAt: 0,
  updatedAt: 0,
  ...over,
});

const PAPERS = [
  paper('old', { title: 'Beta 10', year: 1999, createdAt: 1, authors: [{ family: 'Émile' }] }),
  paper('untitled', { createdAt: 2, davNodeId: 'n2', fileName: 'Report.PDF' }),
  paper('new', {
    title: 'beta 9',
    year: 2026,
    createdAt: 3,
    davNodeId: 'n1',
    pieceKind: 'page',
    backlinkCount: 2,
    authors: [{ literal: 'Zebra Lab' }],
  }),
  paper('word', {
    title: '가설',
    year: 2026,
    createdAt: 4,
    davNodeId: 'n3',
    pieceKind: 'passage',
    fileName: 'was.pdf',
    authors: [{ family: 'fisher', given: 'R.' }],
  }),
];

const keys = (filter: Partial<PaperFilter>, sort: PaperSort = 'added', noted: string[] = []) =>
  listedPapers(
    PAPERS,
    { ...NO_FILTER, ...filter },
    sort,
    'en',
    new Set(noted.map((itemKey) => paperKey(paper(itemKey)))),
  ).map(({ itemKey }) => itemKey);

describe('the filters of the library', () => {
  it('leave the papers with a PDF, not with a file of another kind', () => {
    expect(keys({ pdf: true })).toEqual(['new', 'untitled']);
  });

  it('leave the papers cited, of a year, or with notes, and those of all that are chosen', () => {
    expect(keys({ cited: true })).toEqual(['new']);
    expect(keys({ year: 2026 })).toEqual(['word', 'new']);
    expect(keys({ notes: true }, 'added', ['old', 'word'])).toEqual(['word', 'old']);
    expect(keys({ notes: true, year: 2026 }, 'added', ['old', 'word'])).toEqual(['word']);
    expect(keys({ notes: true })).toEqual([]);
  });

  it('offer each year once, the newest first', () => {
    expect(yearsOf(PAPERS)).toEqual([2026, 1999]);
  });

  it('offer a year where it leaves a paper out, one of no year too', () => {
    const [dated, undated] = [paper('a', { year: 2024 }), paper('b')];
    expect(yearsDiffer([dated, undated])).toBe(true);
    expect(yearsDiffer([dated, paper('c', { year: 2024 })])).toBe(false);
    expect(yearsDiffer([undated, paper('d', { year: null })])).toBe(false);
  });
});

describe('the rest of the library', () => {
  const [a, b, c, d] = [paper('a'), paper('b'), paper('c'), paper('d')];

  it('goes on from the last paper read', () => {
    expect(joined([], [a, b])).toEqual([a, b]);
    expect(joined([a, b], [b, c, paper('a', { libraryId: 'another' })])).toHaveLength(4);
    expect(joined([a, b], [b])).toEqual([a, b]);
  });

  it('is not told where the list changed in between', () => {
    // One further down was changed and came to the top; one read was deleted; none is left.
    expect(joined([a, b], [a, b, d])).toBeUndefined();
    expect(joined([a, b], [c, d])).toBeUndefined();
    expect(joined([a, b], [])).toBeUndefined();
    expect(joined([a, b], [b, c, a])).toBeUndefined();
  });
});

describe('the orders of the library', () => {
  it('are the server’s own, as the papers come, until another is chosen', () => {
    expect(keys({}, 'updated')).toEqual(['old', 'untitled', 'new', 'word']);
    expect(keys({ year: 2026 }, 'updated')).toEqual(['new', 'word']);
  });

  it('are the newest added, the newest year, the title and the first author, what is missing last', () => {
    expect(keys({}, 'added')).toEqual(['word', 'new', 'untitled', 'old']);
    expect(keys({}, 'year')).toEqual(['word', 'new', 'old', 'untitled']);
    expect(keys({}, 'title')).toEqual(['new', 'old', 'untitled', 'word']);
    expect(keys({}, 'author')).toEqual(['old', 'word', 'new', 'untitled']);
  });

  it('do not depend on the order the papers came in', () => {
    const tied = ['c', 'a', 'b'].map((itemKey) => paper(itemKey, { year: 2020 }));
    for (const from of [tied, [...tied].reverse()]) {
      const listed = listedPapers(from, NO_FILTER, 'year', 'en', new Set());
      expect(listed.map(({ itemKey }) => itemKey)).toEqual(['a', 'b', 'c']);
    }
  });
});
