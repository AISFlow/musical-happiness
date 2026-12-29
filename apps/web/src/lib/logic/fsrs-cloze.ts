/**
 * Pure Cloze deletion parser matching the server's (`crates/model/src/fsrs/cloze.rs`):
 * `{{cN::answer}}`, `{{cN::answer::hint}}`, and bare `{{answer}}` / `{{answer::hint}}`.
 */

import { FSRS } from '$lib/api/contract-bounds.ts';

export type ClozeSegment =
  | { readonly kind: 'text'; readonly text: string }
  | {
      readonly kind: 'cloze';
      readonly index: number;
      readonly answer: string;
      readonly hint: string | undefined;
      readonly active: boolean;
    };

const MIN_CLOZE_INDEX = FSRS.clozeIndexMin;
const MAX_CLOZE_INDEX = FSRS.clozeIndexMax;

interface Deletion {
  readonly index: number;
  readonly answer: string;
  readonly hint: string | undefined;
}

/**
 * What stands between `{{` and `}}`, or `undefined` where it hides nothing. The number is
 * read as the server reads it: `C2` and `c02` are the second deletion, and one out of range
 * is no deletion at all, rather than an answer `C2` with the real one as its hint.
 */
function parseDeletion(raw: string): Deletion | undefined {
  const [prefix = '', digits] = /^[cC](\d+)::/.exec(raw) ?? [];
  const index = digits === undefined ? MIN_CLOZE_INDEX : Number(digits);
  if (index < MIN_CLOZE_INDEX || index > MAX_CLOZE_INDEX) return undefined;
  const body = raw.slice(prefix.length);
  const sep = body.indexOf('::');
  const answer = (sep >= 0 ? body.slice(0, sep) : body).trim();
  if (answer === '') return undefined;
  const hint = sep >= 0 ? body.slice(sep + 2).trim() || undefined : undefined;
  return { index, answer, hint };
}

interface BracePair {
  readonly open: number;
  close: number | undefined;
}

/**
 * Every `{{` of `source` with the `}}` that closes it, if one does, in one pass and by the
 * server's rules (`match_double_braces`): single braces inside, as of `\frac{1}{2}`, are
 * paired first, and one after a backslash is not counted.
 */
function bracePairs(source: string): BracePair[] {
  const pairs: BracePair[] = [];
  const unclosed: { pair: BracePair; depth: number }[] = [];
  let at = 0;
  while (at < source.length) {
    const within = unclosed.at(-1);
    const char = source[at];
    const double = char === source[at + 1];
    if (char === '\\' && within) {
      at += 2;
    } else if (char === '{' && double) {
      const pair = { open: at, close: undefined };
      pairs.push(pair);
      unclosed.push({ pair, depth: 0 });
      at += 2;
    } else if (char === '}' && double && within?.depth === 0) {
      within.pair.close = at;
      unclosed.pop();
      at += 2;
    } else {
      if (within && char === '{') within.depth += 1;
      if (within && char === '}' && within.depth > 0) within.depth -= 1;
      at += 1;
    }
  }
  return pairs;
}

/** Parses `source` into ordered text and Cloze segments with `activeIndex` marked active. */
export function parseClozeSegments(source: string, activeIndex = 1): ClozeSegment[] {
  const segments: ClozeSegment[] = [];
  let from = 0;
  for (const { open, close } of bracePairs(source)) {
    if (open < from || close === undefined) continue;
    const deletion = parseDeletion(source.slice(open + 2, close));
    if (!deletion) continue;
    if (open > from) segments.push({ kind: 'text', text: source.slice(from, open) });
    segments.push({ kind: 'cloze', ...deletion, active: deletion.index === activeIndex });
    from = close + 2;
  }
  if (from < source.length) segments.push({ kind: 'text', text: source.slice(from) });
  return segments;
}

/** Sorted unique cloze deletion indices present in `source`. */
export function clozeIndicesOf(source: string): number[] {
  const indices = new Set<number>();
  for (const segment of parseClozeSegments(source, 1)) {
    if (segment.kind === 'cloze') indices.add(segment.index);
  }
  return [...indices].sort((a, b) => a - b);
}

/** True when `source` contains at least one valid `{{c1::...}}` or `{{...}}` deletion. */
export function hasClozeSyntax(source: string): boolean {
  return clozeIndicesOf(source).length > 0;
}

/** Wraps the selected range `[start, end)` in `{{cN::...}}` and returns the updated text and caret. */
export function wrapSelectionAsCloze(
  text: string,
  start: number,
  end: number,
  index = 1,
): { text: string; caret: number } {
  const safeIndex = Math.max(MIN_CLOZE_INDEX, Math.min(MAX_CLOZE_INDEX, Math.trunc(index)));
  const from = Math.max(0, Math.min(start, text.length));
  const to = Math.max(from, Math.min(end, text.length));
  const selected = text.slice(from, to) || 'answer';
  const wrapped = `{{c${safeIndex}::${selected}}}`;
  return {
    text: text.slice(0, from) + wrapped + text.slice(to),
    caret: from + wrapped.length,
  };
}
