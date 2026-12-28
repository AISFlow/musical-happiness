/**
 * Flashcards drafted from the highlights of an article, by rule and not by a model: a question
 * answered by the passage (`qa`), or the passage with a phrase of it hidden (`cloze`). Each
 * says where it is from on its back, and is anchored to its highlight as the server anchors
 * the card it makes of one (`card_request`, crates/server/src/app/reader/records.rs).
 */
import { FSRS } from '$lib/api/contract-bounds.ts';

import { oneLine, sourceOf, type CitedArticle } from './reader-digest.ts';

export interface CardText {
  front: string;
  back: string;
}

/** A heading of the article, by where it starts in the text. */
export interface Section {
  readonly start: number;
  readonly text: string;
}

interface Passage {
  readonly quoteText: string;
  readonly note: string;
  readonly startOffset: number;
}

type Source = Pick<CitedArticle, 'title' | 'siteName' | 'url' | 'canonicalUrl'>;

/** Where a passage is from: the article and its site, and the address under them. */
function citation(article: Source): string {
  const names = [article.title, article.siteName].map(oneLine).filter(Boolean);
  const href = sourceOf(article);
  return [`— ${names.join(', ')}`, ...(href ? [href] : [])].join('\n');
}

/** The reader's own note asks; without one, the article and the heading the passage is under. */
export function qaCard(
  article: Source,
  passage: Passage,
  sections: readonly Section[] = [],
): CardText {
  const section = sections.findLast(({ start }) => start <= passage.startOffset)?.text ?? '';
  const asked =
    passage.note.trim() || [oneLine(article.title), section].filter(Boolean).join(' — ');
  return { front: asked, back: `${passage.quoteText.trim()}\n\n${citation(article)}` };
}

/** `text` with every `pair` in it held apart by a space, so that it is no mark of a deletion. */
function apart(text: string, pair: string): string {
  let held = text;
  while (held.includes(pair)) held = held.replaceAll(pair, `${pair[0]} ${pair[1]}`);
  return held;
}

/**
 * A phrase that cannot end or split the deletion it is put in: no `{{`, `}}` or `::`, and no
 * `}` or `:` at its edges, where it would make one with the deletion's own (`cloze_safe`).
 */
export function clozeSafe(phrase: string): string {
  const safe = apart(apart(apart(phrase, '{{'), '}}'), '::');
  return `${safe.startsWith(':') ? ' ' : ''}${safe}${/[}:]$/.test(safe) ? ' ' : ''}`;
}

/** What a passage sets in quotation marks. */
const QUOTED = /[“"「『]([^“”"「」『』\n]{2,60})[”"」』]/;
const WORD = /[\p{L}\p{N}\p{M}]+(?:['’-][\p{L}\p{N}\p{M}]+)*/gu;

/** The phrase to hide where none was chosen: what is quoted, else the longest word, else all. */
function keyPhrase(text: string): [start: number, end: number] {
  const quoted = QUOTED.exec(text);
  if (quoted?.[1]) return [quoted.index + 1, quoted.index + 1 + quoted[1].length];
  let longest: [number, number] | undefined;
  for (const { 0: word, index } of text.matchAll(WORD)) {
    if (!longest || word.length > longest[1] - longest[0]) longest = [index, index + word.length];
  }
  return longest ?? [0, text.length];
}

/** Where the marks of the deletions of `front` are: `{{c1::` before a phrase, `}}` or `::hint}}` after. */
function marksOf(front: string): [from: number, to: number][] {
  const marks: [number, number][] = [];
  for (let open = front.indexOf('{{'); open >= 0;) {
    const close = front.indexOf('}}', open + 2);
    if (close < 0) break;
    const body = open + 2 + (/^c\d+::/.exec(front.slice(open + 2, close))?.[0].length ?? 0);
    const hint = front.indexOf('::', body);
    marks.push([open, body], [hint >= 0 && hint < close ? hint : close, close + 2]);
    open = front.indexOf('{{', close + 2);
  }
  return marks;
}

/**
 * `front` with the words from `start` to `end` hidden, and what was hidden before shown again:
 * a card is reviewed by one deletion. Where no words are chosen, a phrase is found.
 */
export function hideWords(front: string, start: number, end: number): string {
  const marks = marksOf(front);
  const text = marks.reduceRight((kept, [from, to]) => kept.slice(0, from) + kept.slice(to), front);
  const moved = (at: number): number =>
    marks.reduce((left, [from, to]) => left - Math.max(0, Math.min(at, to) - from), at);
  const chosen = text.slice(moved(start), moved(end));
  const from = moved(start) + chosen.length - chosen.trimStart().length;
  const [first, last] = chosen.trim() ? [from, from + chosen.trim().length] : keyPhrase(text);
  const before = text.slice(0, first);
  const phrase = clozeSafe(text.slice(first, last));
  return `${before}${before.endsWith('{') ? ' ' : ''}{{c1::${phrase}}}${text.slice(last)}`;
}

/** The passage with a phrase of it hidden. */
export function clozeCard(article: Source, passage: Passage): CardText {
  const text = apart(apart(passage.quoteText.trim(), '{{'), '}}');
  return { front: hideWords(text, 0, 0), back: citation(article) };
}

/** What a card made of a highlight is anchored to: the article, and the highlight in it. */
export function cardSource(itemId: string, highlight: { id: string; quoteText: string }) {
  return {
    kind: 'reader' as const,
    targetId: itemId,
    sectionAnchor: anchorOf(highlight.id),
    quote: Array.from(oneLine(highlight.quoteText)).slice(0, FSRS.sourceQuoteMaxChars).join(''),
  };
}

/** How the source of a card names the highlight it was made of. */
export const anchorOf = (highlightId: string): string => `hl-${highlightId}`;
