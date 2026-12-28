/**
 * What the reader narrows by without asking the server: the highlights of the article open,
 * by their colour and words, and the articles already listed, by where they are from and
 * whether anything of them is highlighted.
 */
import { foldCase } from './text.ts';

/** The host of an address, or the address where it is none. */
export function hostOf(url: string): string {
  try {
    return new URL(url).hostname;
  } catch {
    return url;
  }
}

/** Whether every word of `query` is in one of `texts`, whatever its case. */
function hasWords(query: string, texts: readonly string[]): boolean {
  const text = foldCase(texts.join('\n'));
  return foldCase(query)
    .split(/\s+/)
    .every((word) => text.includes(word));
}

/** How many highlights there are of each colour; a colour with none is not in it. */
export function countColors<C extends string>(
  highlights: readonly { readonly color: C }[],
): ReadonlyMap<C, number> {
  const counts = new Map<C, number>();
  for (const { color } of highlights) counts.set(color, (counts.get(color) ?? 0) + 1);
  return counts;
}

/** The highlights of `color` (all without one) with `query` in the passage or its note. */
export function narrowHighlights<
  T extends { readonly quoteText: string; readonly note: string; readonly color: string },
>(highlights: readonly T[], color: string | undefined, query: string): T[] {
  return highlights.filter(
    (one) =>
      (color === undefined || one.color === color) && hasWords(query, [one.quoteText, one.note]),
  );
}

interface ListedArticle {
  readonly title: string;
  readonly author: string;
  readonly siteName: string;
  readonly url: string;
  readonly highlightCount: number;
}

/** The articles with `query` in their title, author, site or domain; `highlighted` ones alone if asked. */
export function narrowArticles<T extends ListedArticle>(
  articles: readonly T[],
  highlighted: boolean,
  query: string,
): T[] {
  return articles.filter(
    (one) =>
      (!highlighted || one.highlightCount > 0) &&
      hasWords(query, [one.title, one.author, one.siteName, hostOf(one.url)]),
  );
}
