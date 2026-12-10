/**
 * The line under a paper's title in a citation's preview (CitationPreviewPopover.svelte):
 * its authors as the library writes them (snippet.ts `formatAuthors`, which a test holds
 * equal), its year and its venue. Written here and not imported from the library's
 * screen, so that the preview shares no module with it: one shared would be a chunk of
 * its own, named in the shell beside the library's page.
 */
import type { LibraryItemView } from '$lib/state/library-types.ts';

/** `authors` as the library lists them: `Family, Given; …`. */
export function authorsLine(authors: LibraryItemView['authors']): string {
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

/** The authors, the year and the venue of `item`, those it has. */
export function citationByline(item: Pick<LibraryItemView, 'authors' | 'year' | 'venue'>): string {
  return [authorsLine(item.authors), item.year ? String(item.year) : '', item.venue ?? '']
    .filter((part) => part !== '')
    .join(' · ');
}
