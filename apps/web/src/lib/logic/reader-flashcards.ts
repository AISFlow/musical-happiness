/**
 * Flashcards drafted from the highlights of an article, by rule and not by a model: a question
 * answered by the passage (`qa`), or the passage with a phrase of it hidden (`cloze`). Each
 * says where it is from on its back, and is anchored to its highlight as the server anchors
 * the card it makes of one (`card_request`, crates/server/src/app/reader/records.rs).
 */
import { FSRS } from '$lib/api/contract-bounds.ts';

import { hasClozeSyntax, parseClozeSegments } from './fsrs-cloze.ts';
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

/** `text` as far as a side of a card holds it, with `room` left for what is put to it. */
function fit(text: string, room = 0): string {
  const max = Math.max(0, FSRS.cardTextMaxChars - room);
  // Cut between the halves of a character, it would end in half of one.
  return text.length <= max ? text : text.slice(0, max).replace(/[\uD800-\uDBFF]$/, '');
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
  const from = `\n\n${citation(article)}`;
  return { front: fit(asked), back: `${fit(passage.quoteText.trim(), from.length)}${from}` };
}

/** `text` with every `pair` in it held apart by a space, so that it is no mark of a deletion. */
function apart(text: string, pair: string): string {
  let held = text;
  while (held.includes(pair)) held = held.replaceAll(pair, `${pair[0]} ${pair[1]}`);
  return held;
}

/**
 * A phrase that cannot end or split the deletion it is put in: no `{{`, `}}` or `::`, and no
 * `}` or `:` at its edges, where it would make one with the deletion's own (`cloze_safe`), nor
 * a `\` at its end, which would escape the deletion's. One with a brace left open still can.
 */
export function clozeSafe(phrase: string): string {
  const safe = apart(apart(apart(phrase, '{{'), '}}'), '::');
  return `${safe.startsWith(':') ? ' ' : ''}${safe}${/[}:\\]$/.test(safe) ? ' ' : ''}`;
}

type Span = readonly [start: number, end: number];

/** What a passage sets in quotation marks. */
const QUOTED = /[“"「『]([^“”"「」『』\n]{2,60})[”"」』]/g;
const WORD = /[\p{L}\p{N}\p{M}]+(?:['’-][\p{L}\p{N}\p{M}]+)*/gu;
/** What is no word, and still can be hidden: anything between blanks, braces and escapes. */
const SIGNS = /[^\s{}\\]+/g;

function longestOf(text: string, pattern: RegExp): Span[] {
  let longest: Span | undefined;
  for (const { 0: found, index } of text.matchAll(pattern)) {
    if (!longest || found.length > longest[1] - longest[0]) longest = [index, index + found.length];
  }
  return longest ? [longest] : [];
}

/** The phrases to hide where none was chosen, the best first: what is quoted, the longest word, all. */
function keyPhrases(text: string): Span[] {
  const quoted = Array.from(text.matchAll(QUOTED), ({ 1: words = '', index }): Span => {
    return [index + 1, index + 1 + words.length];
  });
  return [...quoted, ...longestOf(text, WORD), [0, text.length], ...longestOf(text, SIGNS)];
}

/**
 * Where the `}}` of the deletion whose inside begins at `from` is, or -1: past the groups in
 * braces and what a `\` escapes, as the parser of the reviews finds it (fsrs-cloze.ts).
 */
function closeOf(front: string, from: number): number {
  let depth = 0;
  for (let at = from; at < front.length; at += 1) {
    if (front[at] === '\\') at += 1;
    else if (front[at] === '{') depth += 1;
    else if (front[at] === '}') {
      if (depth === 0 && front[at + 1] === '}') return at;
      depth = Math.max(0, depth - 1);
    }
  }
  return -1;
}

/** Where the marks of the deletions of `front` are: `{{c1::` before a phrase, `}}` or `::hint}}` after. */
function marksOf(front: string): Span[] {
  const marks: Span[] = [];
  for (let open = front.indexOf('{{'); open >= 0;) {
    const close = closeOf(front, open + 2);
    if (close < 0) break;
    // Braces around nothing are no deletion, but text.
    if (hasClozeSyntax(front.slice(open, close + 2))) {
      const named = /^c[1-9]\d*::(?=[^])/.exec(front.slice(open + 2, close))?.[0] ?? '';
      const body = open + 2 + named.length;
      const hint = front.indexOf('::', body);
      marks.push([open, body], [hint >= 0 && hint < close ? hint : close, close + 2]);
    }
    open = front.indexOf('{{', close + 2);
  }
  return marks;
}

/** `text` with `[start, end)` hidden and nothing else; undefined where a review would read it otherwise. */
function hidden(text: string, [start, end]: Span): string | undefined {
  const before = text.slice(0, start);
  const phrase = clozeSafe(text.slice(start, end));
  const front = `${before}${before.endsWith('{') ? ' ' : ''}{{c1::${phrase}}}${text.slice(end)}`;
  const [deletion, ...others] = parseClozeSegments(front).filter(({ kind }) => kind === 'cloze');
  const whole = deletion?.kind === 'cloze' && deletion.answer === phrase.trim();
  return whole && others.length === 0 ? front : undefined;
}

/**
 * `front` with the words from `start` to `end` hidden, and what was hidden before shown again:
 * a card is reviewed by one deletion. Where no words are chosen, a phrase is found. Words that
 * cannot be hidden, as a brace alone, leave `front` as it is.
 */
export function hideWords(front: string, start: number, end: number): string {
  const marks = marksOf(front);
  const text = marks.reduceRight((kept, [from, to]) => kept.slice(0, from) + kept.slice(to), front);
  const moved = (at: number): number =>
    marks.reduce((left, [from, to]) => left - Math.max(0, Math.min(at, to) - from), at);
  const chosen = text.slice(moved(start), moved(end));
  const from = moved(start) + chosen.length - chosen.trimStart().length;
  const phrases = chosen.trim() ? [[from, from + chosen.trim().length] as const] : keyPhrases(text);
  for (const phrase of phrases) {
    const made = hidden(text, phrase);
    if (made !== undefined) return made;
  }
  return front;
}

/** What hiding a phrase puts to a text at most: its marks, and the spaces around it. */
const MARKS = '{{c1::}}'.length + 3;

/** The passage with a phrase of it hidden. */
export function clozeCard(article: Source, passage: Passage): CardText {
  const text = fit(apart(apart(passage.quoteText.trim(), '{{'), '}}'), MARKS);
  return { front: hideWords(text, 0, 0), back: fit(citation(article)) };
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
