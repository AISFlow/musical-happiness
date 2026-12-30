/**
 * What the search of a published site shows of a page it found: the words looked for,
 * told apart in the page's title and in the text around the first of them. Each is given
 * as pieces of text, for the screen to draw as text.
 */
import { matchParts, type TextPart } from '$lib/logic/wiki-text-match.ts';

/** How many letters are shown before the first word found. */
const LEAD = 32;

/** The most words of a query the server looks for (`SEARCH_MAX_WORDS`, app/public_sites.rs). */
const WORDS_MAX = 8;

/** The words of a query, as the search takes them: a page found holds each. */
export const searchWords = (query: string): string[] => [
  ...new Set(
    query
      .split(/\p{White_Space}+/u)
      .filter(Boolean)
      .slice(0, WORDS_MAX),
  ),
];

/** `text` in pieces, each place that is one of `words` a piece of its own. */
export function markWords(text: string, words: readonly string[]): TextPart[] {
  const shown = text.normalize('NFC');
  const found = words
    .flatMap((word) => matchParts(shown, word))
    .filter(({ matched }) => matched)
    .sort((one, other) => one.at - other.at);
  const parts: TextPart[] = [];
  const add = (from: number, to: number, matched: boolean): void => {
    if (to > from) parts.push({ at: from, text: shown.slice(from, to), matched });
  };
  let done = 0;
  for (const { at, text: piece } of found) {
    // Two words may stand in each other: what one has marked is not marked again.
    const from = Math.max(done, at);
    const to = Math.max(from, at + piece.length);
    add(done, from, false);
    add(from, to, true);
    done = to;
  }
  add(done, shown.length, false);
  return parts;
}

/**
 * The text a page was found by, from shortly before the first of `words` in it: the two
 * lines there are for it always show one. A text cut there begins with an ellipsis.
 */
export function excerpt(text: string, words: readonly string[]): TextPart[] {
  const parts = markWords(text, words);
  const first = parts.findIndex(({ matched }) => matched);
  const before = parts[0];
  if (first !== 1 || !before || before.text.length <= LEAD) return parts;
  const tail = before.text.slice(-LEAD);
  // From the beginning of a word, where a space tells one.
  const lead = tail.slice(tail.search(/\s/) + 1).replace(/^[\uDC00-\uDFFF]/, '');
  return [{ at: before.at, text: `…${lead}`, matched: false }, ...parts.slice(1)];
}
