/**
 * Papers of the library side by side: what is told of each, column by column, and the table
 * that is shown (features/library/PaperCompareMatrix.svelte) and saved, with the papers as
 * its rows or, turned, as its columns.
 *
 * What a reader marked in a paper is read from its annotations. The library keeps no record
 * of what was read, so the furthest page with a mark is told as that and no more.
 */
import type { ExportCell } from './properties.ts';

export const COMPARE_COLUMNS = [
  'title',
  'authors',
  'year',
  'venue',
  'marked',
  'highlights',
  'excerpts',
  'notes',
  'doi',
] as const;
export type CompareColumn = (typeof COMPARE_COLUMNS)[number];

/** The columns read from a paper's annotations, which a guest of the workspace may not read. */
export const MARK_COLUMNS: ReadonlySet<CompareColumn> = new Set([
  'marked',
  'highlights',
  'excerpts',
  'notes',
]);

/** How many highlights, and how many notes, are quoted of a paper. */
const QUOTED = 3;
/** The most characters of one of them. */
const QUOTE_MAX = 200;

/** An annotation as the comparison reads it. */
export interface PaperMark {
  readonly text?: string | null | undefined;
  readonly comment?: string | null | undefined;
  readonly pageLabel?: string | null | undefined;
  readonly position: { readonly pageIndex: number };
}

export interface MarkSummary {
  /** How many annotations were read. */
  readonly count: number;
  /** There are more than were read. */
  readonly more: boolean;
  /** The first highlights, each cut short, with its page. */
  readonly excerpts: readonly string[];
  /** The first comments, each cut short, with its page. */
  readonly notes: readonly string[];
  /** The number of the furthest page with a mark on it, from 1; undefined without a mark. */
  readonly furthest: number | undefined;
}

/** What became of reading a paper's annotations. */
export type PaperMarks = MarkSummary | 'reading' | 'failed';

export interface ComparedPaper {
  /** The key a page cites it by: `kim2026attention`. */
  readonly citation: string;
  readonly title: string;
  readonly authors: string;
  readonly year: number | undefined;
  readonly venue: string;
  /** The address its DOI resolves at; empty without one. */
  readonly doi: string;
  /** The pages of its file; 0 where they are not known. */
  readonly pages: number;
  readonly marks: PaperMarks;
}

/** The words of the table, in the reader's language. */
export interface CompareWords {
  readonly citation: string;
  readonly columns: Readonly<Record<CompareColumn, string>>;
  readonly page: (label: string) => string;
  /** `page` is the furthest page with a mark, of `total` where that is known (else 0). */
  readonly markedTo: (page: number, total: number) => string;
  readonly unmarked: string;
  /** None among those read, where there are more. */
  readonly unmarkedYet: string;
  readonly reading: string;
  readonly failed: string;
}

/** `text` on one line, cut between its characters where it is long. */
function short(text: string): string {
  const letters = Array.from(text.replace(/\s+/g, ' ').trim());
  return letters.length > QUOTE_MAX
    ? `${letters
        .slice(0, QUOTE_MAX - 1)
        .join('')
        .trimEnd()}…`
    : letters.join('');
}

const pageOf = (mark: PaperMark): string =>
  mark.pageLabel?.trim() || String(mark.position.pageIndex + 1);

/** What a paper's annotations come to; `marks` are in the order of its pages. */
export function summarized(
  marks: readonly PaperMark[],
  more: boolean,
  page: CompareWords['page'],
): MarkSummary {
  const quoted = (of: (mark: PaperMark) => string | null | undefined): string[] =>
    marks
      .flatMap((mark) => {
        const text = short(of(mark) ?? '');
        return text === '' ? [] : [`${text} (${page(pageOf(mark))})`];
      })
      .slice(0, QUOTED);
  const furthest = marks.reduce((most, mark) => Math.max(most, mark.position.pageIndex + 1), 0);
  return {
    count: marks.length,
    more,
    excerpts: quoted((mark) => mark.text),
    notes: quoted((mark) => mark.comment),
    furthest: furthest || undefined,
  };
}

/** What `column` holds of `paper`. */
export function compareCell(
  paper: ComparedPaper,
  column: CompareColumn,
  words: CompareWords,
): ExportCell {
  if (column === 'year') return paper.year ?? '';
  if (column === 'title' || column === 'authors' || column === 'venue' || column === 'doi') {
    return paper[column];
  }
  const { marks, pages } = paper;
  if (typeof marks === 'string') return words[marks];
  switch (column) {
    case 'marked':
      if (marks.furthest === undefined) return marks.more ? words.unmarkedYet : words.unmarked;
      // Of a part of its marks the furthest page is not known, only one it is not before.
      return marks.more
        ? `${words.markedTo(marks.furthest, 0)}+`
        : words.markedTo(marks.furthest, pages);
    case 'highlights':
      return marks.more ? `${String(marks.count)}+` : marks.count;
    case 'excerpts':
    case 'notes':
      return marks[column].join('\n');
  }
}

/**
 * The table of `papers`: a heading row, then a paper in each row, its citation first; turned,
 * a heading row of citations, then a column of the comparison in each row, its name first.
 */
export function compareTable(
  papers: readonly ComparedPaper[],
  columns: readonly CompareColumn[],
  words: CompareWords,
  turned: boolean,
): ExportCell[][] {
  const rows: ExportCell[][] = [
    [words.citation, ...columns.map((column) => words.columns[column])],
    ...papers.map((paper) => [
      paper.citation,
      ...columns.map((column) => compareCell(paper, column, words)),
    ]),
  ];
  if (!turned) return rows;
  return (rows[0] ?? []).map((_, at) => rows.map((row) => row[at] ?? ''));
}
