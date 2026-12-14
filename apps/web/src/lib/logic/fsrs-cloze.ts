/**
 * Pure Cloze deletion parser matching the server's `{{cN::answer}}`,
 * `{{cN::answer::hint}}`, and bare `{{answer}}` / `{{answer::hint}}` syntax.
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

interface ParsedDeletion {
  readonly index: number;
  readonly answer: string;
  readonly hint: string | undefined;
}

function parseInnerDeletion(raw: string): ParsedDeletion | undefined {
  const numbered = /^c([1-9]\d*)::([\s\S]+)$/.exec(raw);
  if (numbered) {
    const index = Number(numbered[1]);
    if (!Number.isSafeInteger(index) || index < MIN_CLOZE_INDEX || index > MAX_CLOZE_INDEX) {
      return undefined;
    }
    const body = numbered[2] ?? '';
    const sep = body.indexOf('::');
    const answer = (sep >= 0 ? body.slice(0, sep) : body).trim();
    if (answer === '') return undefined;
    const hint = sep >= 0 ? body.slice(sep + 2).trim() || undefined : undefined;
    return { index, answer, hint };
  }
  const sep = raw.indexOf('::');
  const answer = (sep >= 0 ? raw.slice(0, sep) : raw).trim();
  if (answer === '') return undefined;
  const hint = sep >= 0 ? raw.slice(sep + 2).trim() || undefined : undefined;
  return { index: 1, answer, hint };
}

/** Finds the matching `}}` while allowing nested LaTeX braces like `\frac{1}{2}` inside the cloze. */
function findClosingBraces(source: string, bodyStart: number): number {
  let depth = 0;
  let pos = bodyStart;
  while (pos < source.length) {
    if (source[pos] === '\\') {
      pos += 2;
      continue;
    }
    if (source[pos] === '{') {
      depth += 1;
      pos += 1;
      continue;
    }
    if (source[pos] === '}') {
      if (depth === 0 && source[pos + 1] === '}') return pos;
      if (depth > 0) depth -= 1;
      pos += 1;
      continue;
    }
    pos += 1;
  }
  return -1;
}

function pushSegmentText(segments: ClozeSegment[], text: string): void {
  if (text === '') return;
  const last = segments.at(-1);
  if (last?.kind === 'text') {
    segments[segments.length - 1] = { kind: 'text', text: last.text + text };
  } else {
    segments.push({ kind: 'text', text });
  }
}

/** Parses `source` into ordered text and Cloze segments with `activeIndex` marked active. */
export function parseClozeSegments(source: string, activeIndex = 1): ClozeSegment[] {
  const segments: ClozeSegment[] = [];
  let pos = 0;
  while (pos < source.length) {
    const open = source.indexOf('{{', pos);
    if (open < 0) {
      pushSegmentText(segments, source.slice(pos));
      break;
    }
    pushSegmentText(segments, source.slice(pos, open));
    const close = findClosingBraces(source, open + 2);
    if (close < 0) {
      pushSegmentText(segments, source.slice(open));
      break;
    }
    const parsed = parseInnerDeletion(source.slice(open + 2, close));
    if (!parsed) {
      pushSegmentText(segments, source.slice(open, close + 2));
    } else {
      segments.push({
        kind: 'cloze',
        index: parsed.index,
        answer: parsed.answer,
        hint: parsed.hint,
        active: parsed.index === activeIndex,
      });
    }
    pos = close + 2;
  }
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
