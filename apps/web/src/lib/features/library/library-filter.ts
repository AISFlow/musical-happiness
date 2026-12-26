/** Which papers of the library are listed, and in what order. */
import type { LibraryAuthor, LibraryItemView } from '$lib/state/library-types.ts';

export interface PaperFilter {
  /** Those with a PDF. */
  readonly pdf: boolean;
  /** Those a card or a page the reader reads cites. */
  readonly cited: boolean;
  /** Those with notes or highlights in their PDF. */
  readonly notes: boolean;
  /** Those of one year. */
  readonly year: number | undefined;
}

export const NO_FILTER: PaperFilter = { pdf: false, cited: false, notes: false, year: undefined };

/** The first is the server's own order, in which the papers come. */
export const PAPER_SORTS = ['updated', 'added', 'year', 'title', 'author'] as const;
export type PaperSort = (typeof PAPER_SORTS)[number];

type PaperIdentity = Pick<LibraryItemView, 'ownerId' | 'libraryId' | 'itemKey'>;

/** What tells a paper from every other: its owner, their library, and its key there. */
export const paperKey = ({ ownerId, libraryId, itemKey }: PaperIdentity): string =>
  `${ownerId}:${libraryId}:${itemKey}`;

/** The papers of `list`, or of annotations made in them, by their {@link paperKey}. */
export const keysOf = (list: readonly PaperIdentity[]): ReadonlySet<string> =>
  new Set(list.map(paperKey));

/**
 * `read` and the page after it, which starts with the last paper of `read`. Undefined where
 * it does not, or repeats one: the list changed in between, each paper after the change
 * moved by a place, and one of them may be in neither.
 */
export function joined(
  read: readonly LibraryItemView[],
  page: readonly LibraryItemView[],
): readonly LibraryItemView[] | undefined {
  const [last, start] = [read.at(-1), page[0]];
  if (!last) return page;
  if (!start || paperKey(start) !== paperKey(last)) return undefined;
  const papers = [...read, ...page.slice(1)];
  return keysOf(papers).size === papers.length ? papers : undefined;
}

export const isFiltering = (filter: PaperFilter): boolean =>
  filter.pdf || filter.cited || filter.notes || filter.year !== undefined;

/** Whether the paper's file is a PDF: by its pieces once it was read, by its name before. */
function hasPdf({ davNodeId, pieceKind, fileName }: LibraryItemView): boolean {
  if (!davNodeId) return false;
  if (pieceKind) return pieceKind === 'page';
  return !fileName || fileName.toLowerCase().endsWith('.pdf');
}

/** Whether a year leaves out any of `papers`: they are of several, or of one and of none known. */
export const yearsDiffer = (papers: readonly LibraryItemView[]): boolean =>
  new Set(papers.map(({ year }) => year ?? undefined)).size > 1;

/** The years of `papers`, the newest first, each once. */
export const yearsOf = (papers: readonly LibraryItemView[]): number[] =>
  [...new Set(papers.flatMap(({ year }) => year ?? []))].sort((a, b) => b - a);

const nameOf = (author: LibraryAuthor | undefined): string =>
  (author?.family || author?.literal || author?.given || '').trim();

type Order = (first: LibraryItemView, second: LibraryItemView) => number;

/** The newest first; papers added at once (an import) by what tells them apart. */
const byAdded: Order = (first, second) => {
  if (first.createdAt !== second.createdAt) return second.createdAt - first.createdAt;
  return paperKey(first) < paperKey(second) ? -1 : 1;
};

/** By the text `of` a paper as `locale` orders text, papers without one last. */
function byText(locale: string, of: (paper: LibraryItemView) => string): Order {
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: 'base' });
  return (first, second) => {
    const [a, b] = [of(first), of(second)];
    if (!a || !b) return Number(!a) - Number(!b);
    return collator.compare(a, b);
  };
}

function orderOf(sort: Exclude<PaperSort, 'updated'>, locale: string): Order {
  switch (sort) {
    case 'added':
      return byAdded;
    case 'year':
      return (first, second) => (second.year ?? -Infinity) - (first.year ?? -Infinity) || 0;
    case 'title':
      return byText(locale, (paper) => (paper.title || paper.fileName || '').trim());
    case 'author':
      return byText(locale, (paper) => nameOf(paper.authors?.[0]));
  }
}

/**
 * The papers of `filter` in the order of `sort`; `papers` are in the server's. `noted` holds the papers with notes or
 * highlights ({@link paperKey}), which a paper itself does not tell.
 */
export function listedPapers(
  papers: readonly LibraryItemView[],
  filter: PaperFilter,
  sort: PaperSort,
  locale: string,
  noted: ReadonlySet<string>,
): LibraryItemView[] {
  const chosen = papers.filter(
    (paper) =>
      (!filter.pdf || hasPdf(paper)) &&
      (!filter.cited || paper.backlinkCount > 0) &&
      (!filter.notes || noted.has(paperKey(paper))) &&
      (filter.year === undefined || paper.year === filter.year),
  );
  if (sort === 'updated') return chosen;
  const order = orderOf(sort, locale);
  return chosen.sort((first, second) => order(first, second) || byAdded(first, second));
}
