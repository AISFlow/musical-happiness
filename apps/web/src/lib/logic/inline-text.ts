/**
 * The inline content of a block as one text, for two bodies to be compared by (inline-diff.ts):
 * a letter stands for each thing in it that is not text, and the text is cut into the pieces it
 * is compared in.
 */
import { countsOne, valueKey, type BodyNode } from './body-nodes.ts';

/** The letter that stands for an inline thing that is not text (a mention, a formula, a break). */
export const ATOM = '￼';

const words = new Intl.Segmenter(undefined, { granularity: 'word' });

export interface Inline {
  text: string;
  /** The inline nodes, each with where it starts and ends in `text`. */
  runs: { from: number; to: number; node: BodyNode }[];
  /** The key of each thing that is not text, by where it is in `text`. */
  atoms: Map<number, string>;
  /** Where the things that count as a word are: not the line breaks. */
  counted: Set<number>;
}

export function inlineOf(block: BodyNode): Inline {
  let text = '';
  const runs: Inline['runs'] = [];
  const atoms = new Map<number, string>();
  const counted = new Set<number>();
  for (const node of block.content ?? []) {
    const from = text.length;
    if (node.type === 'text') text += node.text ?? '';
    else {
      text += ATOM;
      atoms.set(from, node.type + valueKey(node.attrs ?? {}));
      if (countsOne(node.type)) counted.add(from);
    }
    runs.push({ from, to: text.length, node });
  }
  return { text, runs, atoms, counted };
}

export const sameAt = (a: Inline, i: number, b: Inline, j: number): boolean =>
  a.text[i] === b.text[j] && (a.text[i] !== ATOM || a.atoms.get(i) === b.atoms.get(j));

const SPACE = /\s/;
/** Where a text may be cut without cutting a word: at either end, or next to a space. */
export const atBreak = (text: string, at: number): boolean =>
  at === 0 || at === text.length || SPACE.test(text[at - 1] ?? '') || SPACE.test(text[at] ?? '');

export interface Token {
  from: number;
  to: number;
  key: string;
  space: boolean;
}

/** The pieces a text is compared in: lines (of code), runs between spaces, or words (`Intl.Segmenter`'s). */
type Unit = 'lines' | 'chunks' | 'words';

/** The key of a piece of text: the text, each thing in it that is not text by its own key. */
function keyOf(inline: Inline, from: number, segment: string): string {
  if (!segment.includes(ATOM)) return segment;
  let key = '';
  for (let at = 0; at < segment.length; at += 1) {
    const atom = segment[at] === ATOM ? inline.atoms.get(from + at) : undefined;
    key += atom === undefined ? (segment[at] ?? '') : `\u0000${atom}\u0000`;
  }
  return key;
}

const CHUNKS = /\s+|\uFFFC|[^\s\uFFFC]+/g;

export function tokensOf(inline: Inline, from: number, to: number, unit: Unit): Token[] {
  const part = inline.text.slice(from, to);
  const tokens: Token[] = [];
  if (unit === 'chunks') {
    for (const match of part.matchAll(CHUNKS)) {
      const start = from + match.index;
      const segment = match[0];
      tokens.push({
        from: start,
        to: start + segment.length,
        key: keyOf(inline, start, segment),
        space: SPACE.test(segment[0] ?? ''),
      });
    }
    return tokens;
  }
  if (unit === 'lines') {
    // A line and its end are two: the last line, which has no end, is the same line given one.
    // The end of a line with text is as a space between two changes; an empty line is a line.
    let at = 0;
    while (at < part.length) {
      const end = part.indexOf('\n', at);
      const stop = end === -1 ? part.length : end;
      if (stop > at)
        tokens.push({ from: from + at, to: from + stop, key: part.slice(at, stop), space: false });
      if (end !== -1)
        tokens.push({ from: from + end, to: from + end + 1, key: '\n', space: stop > at });
      at = stop + 1;
    }
    return tokens;
  }
  for (const { segment, index } of words.segment(part)) {
    const start = from + index;
    tokens.push({
      from: start,
      to: start + segment.length,
      key: keyOf(inline, start, segment),
      space: /^\s+$/.test(segment),
    });
  }
  return tokens;
}
