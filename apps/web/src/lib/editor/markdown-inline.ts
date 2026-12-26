/**
 * The words of a line as Markdown, for the copy of a body (markdown-copy.ts):
 * what is escaped, how code and an address are written, and where the marks
 * of a text open and close.
 *
 * Markdown reads `**` as a mark by the letters on its two sides: after a
 * bracket or a quotation mark and right before a letter it closes nothing.
 * English parts words by spaces and seldom meets this; Korean writes
 * `"단어"` in bold and `는` right after it. There the mark is written in HTML
 * (`<strong>"단어"</strong>는`), which GitHub's Markdown has too: its words
 * stay as they are read, and a tag stands next to any letter.
 */
import { MARK_TAGS } from './markdown-html-marks.ts';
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
  /** The tag that is the same mark in HTML; none for what is a mark wherever it stands. */
  readonly tag?: string;
}

/** A stretch of a line: what is written for it, and the marks around it. */
export interface Piece {
  readonly written: string;
  readonly marks: readonly Open[];
  /** Whether it is neither code nor between a link's brackets: Markdown links an address in it. */
  readonly isText?: boolean;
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
    .replace(/[`*[\]~$<]|&(?=#?\w+;)/g, '\\$&')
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
  return MARKS.flatMap(([type, opening]): Open[] => {
    const mark = node.marks?.find((each) => each.type === type);
    if (!mark) return [];
    if (type === 'link') return [{ opening, closing: `](${destination(attr(mark, 'href'))})` }];
    return [{ opening, closing: opening, tag: MARK_TAGS[type] }];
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
  // The space that starts code or another link is behind its sign, which the address would take.
  const isSigned = after?.marks?.some(({ type }) => type === 'code' || type === 'link') ?? false;
  return (
    /^https?:\/\/[^\s<>]*[\p{L}\p{N}/]$/u.test(text) &&
    parted(before, /\s$/) &&
    parted(after, /^[\t-\r ]/) &&
    !isSigned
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

/** A space, or the edge of a line. */
const isSpace = (letter: string): boolean => letter === '' || /\s/.test(letter);
/** Punctuation to some readers of Markdown at least: the older ones take no symbol for it. */
const mayPart = (letter: string): boolean => /[\p{P}\p{S}]/u.test(letter);
/** What a mark may stand next to, whatever is on its other side, to all of them. */
const parts = (letter: string): boolean => isSpace(letter) || /[\p{P}!-/:-@[-`{-~]/u.test(letter);

const firstOf = (text: string): string => /^[^]/u.exec(text)?.[0] ?? '';
const lastOf = (text: string): string => /[^]$/u.exec(text.slice(-2))?.[0] ?? '';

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
  return pieces.map((piece) => ({
    ...piece,
    marks: piece.marks.map((mark) =>
      mark.opening === '*' ? { ...mark, opening: '_', closing: '_' } : mark,
    ),
  }));
}

/** What closes and what opens before piece `index`, and how many marks go on over that edge. */
function edgeAt(
  pieces: readonly Piece[],
  index: number,
): { kept: number; closing: string; opening: string } {
  const [open, marks] = [pieces[index - 1]?.marks ?? [], pieces[index]?.marks ?? []];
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
    kept,
    closing: closed.map(({ closing }) => closing).join(''),
    opening: marks
      .slice(kept)
      .map(({ opening }) => opening)
      .join(''),
  };
}

/**
 * Which mark Markdown takes for letters before piece `index`: the outermost that closes there or
 * the outermost that opens. It does where the mark is between a letter outside and a sign inside.
 */
function refusedAt(pieces: readonly Piece[], index: number): 'closing' | 'opening' | undefined {
  const { closing, opening } = edgeAt(pieces, index);
  // Marks of one kind in a row are read as one, so the sign inside is past all of them.
  const closes = /([*~_])\1*$/.exec(closing)?.[0] ?? '';
  const opens = /^([*~_])\1*/.exec(opening)?.[0] ?? '';
  const before = lastOf(pieces[index - 1]?.written ?? '');
  const after = firstOf(pieces[index]?.written ?? '');
  // GitHub looks past the `~` beside a `*` or a `_` for the letter outside.
  const next = closes.startsWith('~') ? opening : opening.replace(/^~+/, '');
  const last = opens.startsWith('~') ? closing : closing.replace(/~+$/, '');
  // `_` inside a word is never a mark, whatever it stands around.
  const isLetters = (run: string, inside: string, outside: string): boolean =>
    run !== '' && !parts(outside) && (run.startsWith('_') || mayPart(inside));
  if (isLetters(closes, closing.at(-closes.length - 1) ?? before, next.at(0) ?? after))
    return 'closing';
  if (isLetters(opens, opening.at(opens.length) ?? after, last.at(-1) ?? before)) return 'opening';
  return undefined;
}

/**
 * Pieces whose marks are read as marks: one that would be letters where it opens or closes is
 * written in HTML at both its ends. Its tags are signs to a mark right outside or inside it,
 * which may be letters for that, so the edges from where it opens are looked at again.
 */
function readable(pieces: readonly Piece[]): readonly Piece[] {
  const written = [...pieces];
  for (let index = 0; index <= written.length; index += 1) {
    const refused = refusedAt(written, index);
    if (!refused) continue;
    const { kept } = edgeAt(written, index);
    let from = refused === 'closing' ? index - 1 : index;
    let to = from;
    while (edgeAt(written, from).kept > kept) from -= 1;
    while (edgeAt(written, to + 1).kept > kept) to += 1;
    for (let at = from; at <= to; at += 1) {
      const piece = written[at];
      if (!piece) continue;
      const marks = piece.marks.map((mark, depth) =>
        depth === kept && mark.tag !== undefined
          ? { opening: `<${mark.tag}>`, closing: `</${mark.tag}>` }
          : mark,
      );
      written[at] = { ...piece, marks };
    }
    index = from - 1;
  }
  return written;
}

/** The signs Markdown leaves out of the end of a bare address. */
const NO_SIGN_AFTER_ADDRESS = /[^?!.,:*_~'"]/;

/**
 * Whether an address right before the chunk `from` goes on into it: it does up to a `<` or a
 * space, which to GitHub is one of ASCII alone, not a no-break or an ideographic one.
 */
function goesOn(chunks: readonly string[], from: number): boolean {
  for (let index = from; index < chunks.length; index += 1) {
    const next = NO_SIGN_AFTER_ADDRESS.exec(chunks[index] ?? '')?.[0];
    if (next !== undefined) return !/[\t-\r <]/.test(next);
  }
  return false;
}

/** An address Markdown makes a link of without brackets: all up to a space or a `<`. */
const ADDRESS = /(?:(?:https?|ftp):\/\/|www\.)[^\t-\r <]*/gi;

/**
 * `text` in which no address takes more than itself: a backslash of an escaped sign, which it
 * would show, or, where it goes on past the end, the marks and the link right after it.
 */
function withoutLinks(text: string, isGoingOn: () => boolean): string {
  return text.replace(ADDRESS, (address, at: number) =>
    address.includes('\\') || (at + address.length === text.length && isGoingOn())
      ? address.replace(/(?:https?|ftp)(?=:\/\/)|www(?=\.)/gi, '$&\\')
      : address,
  );
}

/** The end of a link in brackets or of code, and of the marks around it: no address goes on past it. */
const ENDS_IN_LINK_OR_CODE = /(?<!\\)(?:\]\([^()]*\)|`)[*_~]*$/;

/**
 * What breaks a line after `line`: a backslash, which is seen, or two spaces after an address,
 * which would take the backslash. One line at a time: a paragraph may have any number.
 */
export function breakAfter(line: string): string {
  const last = line.split(/[\t-\r <]/).at(-1) ?? '';
  const isAddress = /(?:https?|ftp):\/\/|www\./i.test(last) && !ENDS_IN_LINK_OR_CODE.test(line);
  return isAddress ? '  \n' : '\\\n';
}

/** Pieces after one another, each mark closed only where the next piece is without it. */
export function joined(pieces: readonly Piece[]): string {
  const shown = readable(unmixed(pieces.filter(({ written }) => written !== '')));
  const edges = Array.from({ length: shown.length + 1 }, (_, index) => edgeAt(shown, index));
  // The marks before each piece, then the piece; the marks after the last, then nothing.
  const chunks = edges.flatMap(({ closing, opening }, index) => [
    closing + opening,
    shown[index]?.written ?? '',
  ]);
  for (const [index, { written, isText }] of shown.entries()) {
    const at = 2 * index + 1;
    const next = (edges[index + 1]?.opening ?? '') + (shown[index + 1]?.written ?? '');
    let text = written;
    // `![` would start an image.
    if (text.endsWith('!') && edges[index + 1]?.closing === '' && next.startsWith('[')) {
      text = `${text.slice(0, -1)}\\!`;
    }
    chunks[at] = isText ? withoutLinks(text, () => goesOn(chunks, at + 1)) : text;
  }
  return chunks.join('');
}
