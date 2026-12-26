/**
 * The words of a line as Markdown, for the copy of a body (markdown-copy.ts):
 * what is escaped, how code and an address are written, and where the marks
 * of a text open and close.
 *
 * Markdown reads `**` as a mark by the letters on its two sides: after a
 * bracket or a quotation mark and right before a letter it closes nothing.
 * English parts words by spaces and seldom meets this; Korean writes
 * `"단어"` in bold and `는` right after it. There the letter outside is
 * written as its number (`**"단어"**&#45716;`), which every reader of
 * Markdown shows as the letter, and which is no letter to that rule.
 */
import type { DocMark, DocNode } from './schema.ts';

/** The marks Markdown has, a link outside the others, each with what opens and closes it. */
const MARKS = [
  ['link', '['],
  ['bold', '**'],
  ['italic', '*'],
  ['strike', '~~'],
] as const;

export interface Open {
  readonly opening: string;
  readonly closing: string;
}

/** A stretch of a line: what is written for it, and the marks around it. */
export interface Piece {
  readonly written: string;
  readonly marks: readonly Open[];
}

export const attr = (of: DocNode | DocMark, name: string): string => {
  const value = of.attrs?.[name];
  return typeof value === 'string' ? value : '';
};

/** The most backticks in a row. One by one: a long text of code holds more runs than a call takes arguments. */
export function longestRun(text: string): number {
  let longest = 0;
  for (const [run] of text.matchAll(/`+/g)) longest = Math.max(longest, run.length);
  return longest;
}

/** Text of several lines as one, without the spaces around its line breaks. */
export const inOneLine = (text: string): string =>
  text
    .split(/[\r\n]+/)
    .map((line) => line.trim())
    .filter((line) => line !== '')
    .join(' ');

/** Text as Markdown reads it back: what it would read as a mark inside a line is escaped. */
export function escaped(text: string): string {
  return text
    .replace(/[\r\n]+/g, ' ')
    .replace(/\\(?=[!-/:-@[-`{-~]|$)/g, '\\\\')
    .replace(/[`*[\]~$]|<(?=[a-z/!?]|$)|&(?=#?\w+;)/gi, '\\$&')
    .replace(/(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu, '\\_');
}

export function destination(href: string): string {
  const safe = href
    .replace(/[<>\r\n]/g, (letter) => encodeURIComponent(letter))
    .replace(/\\/g, '%5C')
    .replace(/&(?=#?\w+;)/g, '\\&');
  return /[\s()]/.test(safe) ? `<${safe}>` : safe;
}

export function codeSpan(code: string): string {
  const fence = '`'.repeat(longestRun(code) + 1);
  const padded = /^`|`$/.test(code) || (/^ .* $/.test(code) && code.trim() !== '');
  return padded ? `${fence} ${code} ${fence}` : fence + code + fence;
}

/** What opens and closes the marks of a node, the outermost first. */
export function marksOf(node: DocNode): Open[] {
  return MARKS.flatMap(([type, opening]) => {
    const mark = node.marks?.find((each) => each.type === type);
    if (!mark) return [];
    const closing = type === 'link' ? `](${destination(attr(mark, 'href'))})` : opening;
    return [{ opening, closing }];
  });
}

export const isCode = (node: DocNode): boolean =>
  node.marks?.some(({ type }) => type === 'code') ?? false;

/** Whether a link is its own address, which Markdown reads as one without brackets. */
export function isBareAddress(
  node: DocNode,
  before: DocNode | undefined,
  after: DocNode | undefined,
): boolean {
  const [mark] = node.marks ?? [];
  const text = node.text ?? '';
  if (node.marks?.length !== 1 || mark?.type !== 'link' || attr(mark, 'href') !== text)
    return false;
  const parted = (next: DocNode | undefined, edge: RegExp): boolean =>
    next === undefined || next.type === 'hardBreak' || edge.test(next.text ?? '');
  return (
    /^https?:\/\/[^\s<>]*[\p{L}\p{N}/]$/u.test(text) &&
    parted(before, /\s$/) &&
    parted(after, /^\s/)
  );
}

/**
 * The nodes of a line that are written. A suggested insertion is not in the body yet. Text
 * parted only by what Markdown has no mark for (a comment, a suggested deletion) is one text
 * again, or each part would be escaped without a look at the next (`<` and `b>`).
 */
export function writtenNodes(nodes: readonly DocNode[]): DocNode[] {
  const kept: DocNode[] = [];
  let before = '';
  for (const node of nodes) {
    if (node.marks?.some(({ type }) => type === 'suggestionInsert')) continue;
    const marks = (node.marks ?? []).filter(
      ({ type }) => type === 'code' || MARKS.some(([known]) => known === type),
    );
    const key = JSON.stringify([
      node.type,
      isCode(node),
      marksOf(node).map(({ closing }) => closing),
    ]);
    const last = kept.at(-1);
    if (node.type === 'text' && last && key === before) {
      last.text = (last.text ?? '') + (node.text ?? '');
    } else {
      kept.push({ ...node, marks });
    }
    before = key;
  }
  while (kept.at(-1)?.type === 'hardBreak') kept.pop();
  return kept;
}

/** Backslashes in a row that are counted. */
const MAX_SLASHES = 1000;

/** A space, or the edge of a line. */
const isSpace = (letter: string): boolean => letter === '' || /\s/.test(letter);
/** Punctuation to some readers of Markdown at least: the older ones take no symbol for it. */
const mayPart = (letter: string): boolean => /[\p{P}\p{S}]/u.test(letter);
/** What a mark may stand next to, whatever is on its other side, to all of them. */
const parts = (letter: string): boolean => isSpace(letter) || /[\p{P}!-/:-@[-`{-~]/u.test(letter);

const firstOf = (text: string): string => /^[^]/u.exec(text)?.[0] ?? '';
const lastOf = (text: string): string => /[^]$/u.exec(text.slice(-2))?.[0] ?? '';
const numbered = (letter: string): string => `&#${String(letter.codePointAt(0) ?? 0)};`;

/** `text` with its last letter as a number, which a backslash before it may not take for a sign. */
function endNumbered(text: string, letter: string): string {
  const rest = text.slice(0, -letter.length);
  const slashes = /\\*$/.exec(rest.slice(-MAX_SLASHES))?.[0].length ?? 0;
  return rest + (slashes % 2 === 1 ? '\\' : '') + numbered(letter);
}

/**
 * Pieces whose italics open and close with `_` where bold text and italic text touch: the
 * asterisks of the two would be one run, and which of them closes what is a guess.
 */
function unmixed(pieces: readonly Piece[]): readonly Piece[] {
  const starred = ({ marks }: Piece): string =>
    marks
      .map(({ opening }) => opening)
      .filter((opening) => opening.startsWith('*'))
      .join(' ');
  const mixed = pieces.some((piece, index) => {
    const [here, next] = [starred(piece), pieces[index + 1]];
    return here !== '' && next && starred(next) !== '' && starred(next) !== here;
  });
  if (!mixed) return pieces;
  return pieces.map(({ written, marks }) => ({
    written,
    marks: marks.map((mark) => (mark.opening === '*' ? { opening: '_', closing: '_' } : mark)),
  }));
}

/** Which of the letters around marks that close and open there has to be written as its number. */
function toNumber(
  before: string,
  closing: string,
  opening: string,
  after: string,
): { before: boolean; after: boolean } {
  const marks = closing + opening;
  const first = /^([*~_])\1*/.exec(marks)?.[0] ?? '';
  const last = /([*~_])\1*$/.exec(marks)?.[0] ?? '';
  // What is on the other side of the marks of one kind that stand next to the letter.
  const pastFirst = marks.charAt(first.length) || after;
  const pastLast = marks.charAt(marks.length - last.length - 1) || before;
  // `_` inside a word is never a mark, whatever it stands around.
  const needs = (run: string, past: string): boolean => run.startsWith('_') || mayPart(past);
  return {
    before: first.length > closing.length && needs(first, pastFirst) && !parts(before),
    after: last.length > opening.length && needs(last, pastLast) && !parts(after),
  };
}

/** Pieces after one another, each mark closed only where the next piece is without it. */
export function joined(pieces: readonly Piece[]): string {
  const shown = unmixed(pieces.filter(({ written }) => written !== ''));
  const texts = shown.map(({ written }) => written);
  // The marks that close and open before each piece, and after the last.
  const edges = Array.from({ length: shown.length + 1 }, (_, index) => {
    const [open, marks] = [shown[index - 1]?.marks ?? [], shown[index]?.marks ?? []];
    let kept = 0;
    while (
      kept < open.length &&
      open[kept]?.opening === marks[kept]?.opening &&
      open[kept]?.closing === marks[kept]?.closing
    ) {
      kept += 1;
    }
    const closed = open.slice(kept).reverse();
    return {
      closing: closed.map((mark) => mark.closing).join(''),
      opening: marks
        .slice(kept)
        .map((mark) => mark.opening)
        .join(''),
    };
  });
  for (let index = 0; index < edges.length; index += 1) {
    const { closing = '', opening = '' } = edges[index] ?? {};
    const [last = '', next = ''] = [texts[index - 1], texts[index]];
    const [before, after] = [lastOf(last), firstOf(next)];
    const number = toNumber(before, closing, opening, after);
    if (number.after) texts[index] = numbered(after) + next.slice(after.length);
    if (number.before) {
      texts[index - 1] = endNumbered(last, before);
      // All of that piece was the one letter: what is before it has another neighbour now.
      if (last === before) index -= 2;
    } else if (before === '!' && closing === '' && (opening + next).startsWith('[')) {
      // `![` would start an image.
      texts[index - 1] = `${last.slice(0, -1)}\\!`;
    }
  }
  return edges
    .map(({ closing, opening }, index) => closing + opening + (texts[index] ?? ''))
    .join('');
}
