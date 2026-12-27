/**
 * Papers side by side (logic/paper-compare.ts): what a paper's annotations come to, the
 * table with columns left out and turned, and what becomes of its cells in the two files it
 * is saved as.
 */
import { describe, expect, it } from 'vitest';

import { csvText } from '$lib/logic/csv.ts';
import {
  COMPARE_COLUMNS,
  compareCell,
  compareTable,
  summarized,
  type CompareColumn,
  type ComparedPaper,
  type CompareWords,
  type PaperMark,
} from '$lib/logic/paper-compare.ts';
import { markdownTable } from '$lib/logic/table-export.ts';

const WORDS: CompareWords = {
  citation: 'key',
  columns: Object.fromEntries(COMPARE_COLUMNS.map((column) => [column, column])) as Record<
    CompareColumn,
    string
  >,
  page: (label) => `p. ${label}`,
  markedTo: (page, total) => (total > 0 ? `${String(page)}/${String(total)}` : String(page)),
  unmarked: 'none',
  unmarkedYet: 'none yet',
  reading: 'reading',
  failed: 'failed',
};
const mark = (
  pageIndex: number,
  text?: string,
  comment?: string,
  pageLabel?: string,
): PaperMark => ({
  position: { pageIndex },
  text,
  comment,
  pageLabel,
});
const none = summarized([], false, WORDS.page);
const paper = (over: Partial<ComparedPaper> = {}): ComparedPaper => ({
  citation: 'kim2026',
  title: 'Attention',
  authors: 'Kim, Minji',
  year: 2026,
  venue: 'J. A',
  doi: 'https://doi.org/10.1/a',
  pages: 20,
  marks: none,
  ...over,
});

describe('what the annotations of a paper come to', () => {
  it('quotes the first three of each, by the page as the paper numbers it, on one line', () => {
    const summary = summarized(
      [
        mark(0, 'one\n  line', 'why'),
        mark(4, '  ', undefined),
        mark(2, 'two', undefined, 'iii'),
        mark(1, 'three'),
        mark(3, 'four'),
      ],
      false,
      WORDS.page,
    );
    expect(summary).toEqual({
      count: 5,
      more: false,
      excerpts: ['one line (p. 1)', 'two (p. iii)', 'three (p. 2)'],
      notes: ['why (p. 1)'],
      furthest: 5,
    });
  });

  it('cuts a long one between its characters', () => {
    const [cut = ''] = summarized([mark(0, '😀'.repeat(300))], false, WORDS.page).excerpts;
    expect(cut).toBe(`${'😀'.repeat(199)}… (p. 1)`);
  });

  it.each<[string, ComparedPaper['marks'], CompareColumn, string | number]>([
    ['no mark', none, 'marked', 'none'],
    ['no mark, counted', none, 'highlights', 0],
    ['a mark, of the pages there are', { ...none, count: 1, furthest: 7 }, 'marked', '7/20'],
    ['a part of the marks', { ...none, count: 9, more: true, furthest: 7 }, 'marked', '7+'],
    ['no mark in the part read', { ...none, more: true }, 'marked', 'none yet'],
    ['a part of the marks, counted', { ...none, count: 9, more: true }, 'highlights', '9+'],
    ['several quotes', { ...none, excerpts: ['a', 'b'] }, 'excerpts', 'a\nb'],
    ['marks being read', 'reading', 'notes', 'reading'],
    ['marks that could not be read', 'failed', 'highlights', 'failed'],
  ])('tells %s', (_, marks, column, told) => {
    expect(compareCell(paper({ marks }), column, WORDS)).toBe(told);
  });
});

describe('the table', () => {
  const papers = [paper(), paper({ citation: 'lee2025', title: 'Memory', year: undefined })];

  it('has a paper in each row, and only the columns asked for, in their order', () => {
    expect(compareTable(papers, ['title', 'year'], WORDS, false)).toEqual([
      ['key', 'title', 'year'],
      ['kim2026', 'Attention', 2026],
      ['lee2025', 'Memory', ''],
    ]);
  });

  it('turned, has a paper in each column', () => {
    expect(compareTable(papers, ['title', 'year'], WORDS, true)).toEqual([
      ['key', 'kim2026', 'lee2025'],
      ['title', 'Attention', 'Memory'],
      ['year', 2026, ''],
    ]);
    expect(compareTable(papers, [], WORDS, true)).toEqual([['key', 'kim2026', 'lee2025']]);
  });

  it.each([false, true])('is saved with nothing run and no cell broken (turned: %s)', (turned) => {
    const hostile = paper({ title: '=HYPERLINK("x")', venue: 'a | b\n<script>' });
    const rows = compareTable([hostile], ['title', 'venue'], WORDS, turned);
    expect(csvText(rows)).toContain(`"'=HYPERLINK(""x"")"`);
    const lines = markdownTable(rows).trim().split('\n');
    expect(lines).toHaveLength(rows.length + 1);
    expect(lines.join('')).toContain('a \\| b<br>\\<script>');
  });
});
