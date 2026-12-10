/**
 * Pure character-offset highlighter for NFC snippets returned by `GET /library/search`.
 * Splits `snippet` by Unicode scalar value (code-point) offsets so Svelte templates
 * render highlighted `<mark>` spans with plain text nodes (never `{@html}`).
 */
import type {
  LibraryAuthor,
  PaperSearchHit,
  PieceKind,
  SnippetHighlight,
} from '$lib/state/library-types.ts';

export interface SnippetPart {
  readonly id: number;
  readonly text: string;
  readonly highlighted: boolean;
}

export function sliceHighlightedSnippet(
  snippet: string,
  highlights: readonly SnippetHighlight[],
): SnippetPart[] {
  const chars = Array.from(snippet);
  if (chars.length === 0) return [];
  const spans = [...highlights]
    .filter((h) => h.end > h.start && h.start < chars.length)
    .map((h) => ({ start: Math.max(0, h.start), end: Math.min(chars.length, h.end) }))
    .sort((a, b) => a.start - b.start || a.end - b.end);

  const parts: SnippetPart[] = [];
  let cursor = 0;
  let id = 0;
  for (const span of spans) {
    if (span.start > cursor) {
      parts.push({ id: id++, text: chars.slice(cursor, span.start).join(''), highlighted: false });
    }
    const start = Math.max(cursor, span.start);
    if (span.end > start) {
      parts.push({ id: id++, text: chars.slice(start, span.end).join(''), highlighted: true });
      cursor = span.end;
    }
  }
  if (cursor < chars.length) {
    parts.push({ id, text: chars.slice(cursor).join(''), highlighted: false });
  }
  return parts;
}

export function formatAuthors(authors: readonly LibraryAuthor[] | null | undefined): string {
  if (!authors || authors.length === 0) return '';
  return authors
    .map((author) => {
      if (author.literal) return author.literal;
      if (author.family && author.given) return `${author.family}, ${author.given}`;
      return author.family ?? author.given ?? '';
    })
    .filter((name) => name !== '')
    .join('; ');
}

/**
 * Produces a guaranteed-unique keyed `{#each}` identifier for `PaperSearchHit` rows,
 * separating page hits (`p<N>`) from metadata hits (`meta`) even for the same paper.
 */
export function searchHitKey(hit: PaperSearchHit, index: number): string {
  const pageTag =
    hit.pageNumber === null || hit.pageNumber === undefined ? 'meta' : `p${String(hit.pageNumber)}`;
  return `${hit.ownerId ?? ''}:${hit.libraryId ?? ''}:${hit.itemKey ?? ''}:${hit.davNodeId ?? ''}:${pageTag}:${String(index)}`;
}

/**
 * How the `number`th piece of an indexed file is named, as the server read it
 * (`pieceKind`, by the file's bytes, whatever its name): a page of a PDF (`p.3`), or
 * a passage of a Word or Hangul document, which has no pages of its own (`§3`).
 */
export function pieceLabel(kind: PieceKind | null | undefined, number: number): string {
  return kind === 'passage' ? `§${number}` : `p.${number}`;
}
