/**
 * Flashcards as Markdown (GitHub's) that any editor of notes reads: a heading for the
 * deck and one for each card, its question, its answer and what it is.
 *
 * A card's text is text, never markup: what Markdown would read as a mark is escaped, at
 * the start of a line too. Its formulas (`$…$`) and its code (`` `…` ``) are kept, as
 * Markdown writes them the same way.
 */
import { parseClozeSegments } from './fsrs-cloze.ts';
import { parseMathTokens } from './math-tokens.ts';

/** A line of what a card or the deck is: `State`, `New`. */
export type Detail = readonly [name: string, value: string];

export interface ExportedCard {
  /** What the card is, beside its number: `Cloze`. */
  readonly kind: string;
  readonly cloze: boolean;
  readonly front: string;
  readonly back: string;
  readonly clozeIndex: number;
  /** The words of its source, quoted. */
  readonly quote?: string | undefined;
  readonly details: readonly Detail[];
}

export interface ExportedDeck {
  readonly title: string;
  readonly details: readonly Detail[];
  readonly cards: readonly ExportedCard[];
  /** The names of the parts of a card. */
  readonly words: {
    readonly question: string;
    readonly answer: string;
    readonly notes: string;
    readonly quote: string;
  };
}

/** What may have nothing escaped: inline code (never across a blank line) and candidate URLs. */
const KEPT =
  /(?<!`)(`+)(?!`)((?:(?!\n[ \t]*\n)[\s\S])+?)(?<!`)\1(?!`)|(?:(?:ftp|https?):\/\/|www\.)[^\s<>"`]+/gi;

/** Continuation line inside a multiline code span that would interrupt a CommonMark/GFM paragraph. */
const BLOCK_LINE = /^[ \t]*(?:[-+*#>~=_:<]|`{3,}|\d{1,9}[.)](?:\s|$)|\|)/;

const escapeMarks = (text: string): string =>
  text
    .replace(/[\\`*[\]<>~$|]|&(?=#?\w+;)/g, '\\$&')
    .replace(/(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu, '\\_');

const count = (text: string, mark: string): number => text.split(mark).length - 1;

/**
 * `run` without what is not of the address but of the text around it: a `.` that ends the
 * sentence, a `)` opened before it, a `*` where one stands `before` it too.
 */
function addressOf(run: string, before: string | undefined): string {
  let end = run.length;
  /** The brackets closed in what is left of `run` and never opened. */
  const unopened = {
    ')': count(run, ')') - count(run, '('),
    ']': count(run, ']') - count(run, '['),
  };
  for (; end > 0; end -= 1) {
    const last = run.charAt(end - 1);
    if (last === ')' || last === ']') {
      if (unopened[last] <= 0) break;
      unopened[last] -= 1;
    } else if (!/[.,;:!?']/.test(last) && !(/[*_~]/.test(last) && last === before)) break;
  }
  return run.slice(0, end);
}

function isAddress(text: string): boolean {
  try {
    return new URL(text).host !== '';
  } catch {
    return false;
  }
}

/**
 * `run`, which begins as an address and is none, as text. A reader that links a bare address
 * takes in the `\` of a mark in it, so none in it is left bare: not one further in either.
 * A `www.` without a mark can be linked as it is.
 */
function unlinked(run: string): string {
  const escaped = escapeMarks(run);
  if (escaped === run && /^www\./i.test(run)) return run;
  return escaped.replaceAll(':', '\\:').replace(/www\./gi, (www) => `${www.slice(0, -1)}\\.`);
}

/**
 * Keeps a multiline inline code span inside its paragraph: a continuation line starting
 * with a CommonMark/GFM block marker joins the line before it with a space, which renders
 * identically inside `<code>` while preventing block interruption.
 */
function safeCodeSpan(span: string): string {
  if (!span.includes('\n')) return span;
  const [first = '', ...rest] = span.split('\n');
  let out = first;
  for (const line of rest) {
    out += (BLOCK_LINE.test(line) ? ' ' : '\n') + line;
  }
  return out;
}

/**
 * A formula on one line, without its comments, so that no line of it reads as a list or a
 * heading; and with a space between a `<` and a letter or mark after it, which changes no
 * formula and keeps the two from being taken for a tag.
 */
const formula = (raw: string): string =>
  raw
    .replace(/(?<!\\)%[^\n]*(?=\n)/g, '')
    .replace(/\s*\n\s*/g, ' ')
    .split('<')
    .map((part, at) => (at > 0 && /^[a-z/!?]/i.test(part) ? ` ${part}` : part))
    .join('<');

function proseWithMath(text: string, keep: (value: string) => string): string {
  if (text === '') return '';
  return parseMathTokens(text)
    .map((token) => (token.kind === 'text' ? escapeMarks(token.text) : keep(formula(token.raw))))
    .join('');
}

/**
 * Extracts inline code spans and URLs into single-line placeholders before math parsing,
 * so `$x$` inside a URL is never split as math and multiline code spans are untouched by
 * line-level escaping or hard line breaks.
 */
function extractKept(plain: string, keep: (value: string) => string): string {
  const scanner = new RegExp(KEPT.source, KEPT.flags);
  let out = '';
  let from = 0;
  for (let match = scanner.exec(plain); match !== null; match = scanner.exec(plain)) {
    const [run, ticks] = match;
    if (ticks !== undefined) {
      // Three or more backticks across lines would open a CommonMark fenced code block.
      if (ticks.length >= 3 && run.includes('\n')) {
        scanner.lastIndex = match.index + ticks.length;
        continue;
      }
      out += proseWithMath(plain.slice(from, match.index), keep);
      out += keep(safeCodeSpan(run));
      from = match.index + run.length;
      continue;
    }
    out += proseWithMath(plain.slice(from, match.index), keep);
    const address = addressOf(run, plain[match.index - 1]);
    if (isAddress(address)) {
      // Between `<` and `>` none of it is a mark; what was cut off its end is text again.
      out += keep(`<${address}>`);
      from = match.index + address.length;
      scanner.lastIndex = from;
    } else {
      out += keep(unlinked(run));
      from = match.index + run.length;
    }
  }
  return out + proseWithMath(plain.slice(from), keep);
}

/** A line's indent as spaces that do not break (four of the others open a block of code), and no mark at its start. */
function lineSafe(line: string): string {
  const text = line.trim();
  const indent = line.slice(0, line.length - line.trimStart().length).replace(/\t/g, '    ');
  const marked = text.replace(/^(?=[-+=#])/, '\\').replace(/^(\d{1,9})(?=[.)](?:\s|$))/, '$1\\');
  return text === '' ? '' : '\u{a0}'.repeat(indent.length) + marked;
}

/** `text` as Markdown that reads back as it: its lines kept, an empty one between paragraphs. */
export function textMarkdown(text: string): string {
  const plain = text.replace(/\r\n?/g, '\n').replace(/[^\P{Cc}\n\t]/gu, '');
  let mark = 'FVOCITOK';
  while (plain.includes(mark)) mark += 'X';
  const stored: string[] = [];
  const keep = (value: string): string => {
    const id = stored.length;
    stored.push(value);
    return `${mark}${String(id)}Z`;
  };
  const shaped = extractKept(plain, keep)
    .split('\n')
    .map(lineSafe)
    .join('\n')
    .replace(/^\n+|\n+$/g, '')
    .split(/\n{2,}/)
    .map((paragraph) => paragraph.replace(/\n/g, '  \n'))
    .join('\n\n');
  return shaped.replace(
    new RegExp(`${mark}(\\d+)Z`, 'g'),
    (_, id: string) => stored[Number(id)] ?? '',
  );
}

const lineMarkdown = (text: string): string => textMarkdown(text.replace(/\s+/g, ' ').trim());

const detailsMarkdown = (details: readonly Detail[]): string =>
  details.map(([name, value]) => `- ${lineMarkdown(name)}: ${lineMarkdown(value)}`).join('\n');

const part = (name: string, body: string): string[] =>
  body === '' ? [] : [`**${lineMarkdown(name)}**`, body];

const quoted = (markdown: string): string =>
  markdown
    .split('\n')
    .map((line) => (line === '' ? '>' : `> ${line}`))
    .join('\n');

/** The question of a cloze card with its blank, `[…]` or its hint, and what the blank hides. */
function clozeSides(card: ExportedCard): { question: string; answer: string } {
  const segments = parseClozeSegments(card.front, card.clozeIndex);
  const question = segments
    .map((each) => {
      if (each.kind === 'text') return each.text;
      return each.active ? `[${each.hint ?? '…'}]` : each.answer;
    })
    .join('');
  const answers = segments.flatMap((each) =>
    each.kind === 'cloze' && each.active ? [each.answer] : [],
  );
  return { question, answer: answers.join(' / ') };
}

function cardMarkdown(card: ExportedCard, number: number, words: ExportedDeck['words']): string {
  const { question, answer } = card.cloze
    ? clozeSides(card)
    : { question: card.front, answer: card.back };
  return [
    `## ${number}. ${lineMarkdown(card.kind)}`,
    ...part(words.question, textMarkdown(question)),
    ...part(words.answer, textMarkdown(answer)),
    ...part(words.notes, card.cloze ? textMarkdown(card.back) : ''),
    ...part(words.quote, card.quote ? quoted(textMarkdown(card.quote)) : ''),
    detailsMarkdown(card.details),
  ]
    .filter((block) => block !== '')
    .join('\n\n');
}

/** `deck` as one Markdown file. */
export function deckMarkdown(deck: ExportedDeck): string {
  const head = [`# ${lineMarkdown(deck.title)}`, detailsMarkdown(deck.details)]
    .filter((block) => block !== '')
    .join('\n\n');
  return `${[head, ...deck.cards.map((card, at) => cardMarkdown(card, at + 1, deck.words))].join('\n\n---\n\n')}\n`;
}
