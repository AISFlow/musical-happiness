/**
 * An annotation of a paper as it is quoted elsewhere: what was highlighted, where it is and
 * the mark that cites the paper (`"…" (p. 12) [@kim2026attention]`), then what the reader
 * wrote beside it. A mark without words (an image, a note) gives the note and its source.
 */
import { citationOf } from '$lib/logic/citation-export.ts';
import type { KeyedPaper } from '$lib/logic/citation-export-key.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { LibraryAnnotation } from '$lib/state/library-types.ts';

export interface QuoteBlock {
  /** A quote's block, or a plain paragraph. */
  readonly quoted: boolean;
  readonly text: string;
  /** What tells the paper, after the text: the mark that cites it; empty in a block that cites nothing. */
  readonly citation: string;
}

type Quoted = Pick<LibraryAnnotation, 'text' | 'comment' | 'pageLabel' | 'position'>;

const oneLine = (text: string): string => text.replace(/\s+/g, ' ').trim();

/** The page as the paper numbers it, or its place in the file. */
const pageOf = ({ pageLabel, position }: Quoted): string =>
  oneLine(pageLabel ?? '') || String(position.pageIndex + 1);

/** `citation` is how the source is told: the mark that cites `paper`, unless another is given. */
export function citedQuote(
  annotation: Quoted,
  paper: KeyedPaper,
  citation = citationOf(paper),
): QuoteBlock[] {
  const place = `(p. ${pageOf(annotation)})`;
  const quote = oneLine(annotation.text ?? '');
  const notes = (annotation.comment ?? '')
    .split(/\n\s*\n/)
    .map(oneLine)
    .filter((note) => note !== '');
  const first = quote ? `"${quote}"` : (notes.shift() ?? '');
  return [
    { quoted: quote !== '', text: `${first} ${place}`.trim(), citation },
    ...notes.map((text) => ({ quoted: false, text, citation: '' })),
  ];
}

/** `text` as Markdown reads it back: its marks escaped, and what would begin a list or a heading. */
const escaped = (text: string): string =>
  markdownText(text, ' ')
    .replace(/^(\d+)([.)])/, '$1\\$2')
    .replace(/^[-+=#>]/, '\\$&');

export const quoteMarkdown = (blocks: readonly QuoteBlock[]): string =>
  blocks
    .map(({ quoted, text, citation }) =>
      [quoted ? '>' : '', escaped(text), citation].filter((part) => part !== '').join(' '),
    )
    .join('\n\n');
