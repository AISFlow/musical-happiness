/**
 * Pure scanner splitting plain/Markdown text into text, inline math (`$...$`),
 * and display math (`$$...$$`) tokens while strictly ignoring fenced code
 * blocks, inline code spans, escaped `\$`, and plain currency amounts.
 */

import { LATEX } from '$lib/api/contract-bounds.ts';

export type MathToken =
  | { readonly kind: 'text'; readonly text: string }
  | { readonly kind: 'inline'; readonly latex: string; readonly raw: string }
  | { readonly kind: 'display'; readonly latex: string; readonly raw: string };

const MAX_LATEX_CHARS = LATEX.maxChars;

function isWordChar(char: string | undefined): boolean {
  if (char === undefined) return false;
  return /[\p{L}\p{N}]/u.test(char);
}

function isWhitespace(char: string | undefined): boolean {
  return char !== undefined && /\s/.test(char);
}

function pushText(tokens: MathToken[], chunk: string): void {
  if (chunk === '') return;
  const last = tokens.at(-1);
  if (last?.kind === 'text') {
    tokens[tokens.length - 1] = { kind: 'text', text: last.text + chunk };
  } else {
    tokens.push({ kind: 'text', text: chunk });
  }
}

/** Matches a fenced code block opening at `start` (must be at line start). Returns end index or -1. */
function scanFencedCode(source: string, start: number): number {
  if (start > 0 && source[start - 1] !== '\n') return -1;
  let pos = start;
  let spaces = 0;
  while (pos < source.length && source[pos] === ' ' && spaces < 3) {
    pos += 1;
    spaces += 1;
  }
  const fenceChar = source[pos];
  if (fenceChar !== '`' && fenceChar !== '~') return -1;
  let fenceLen = 0;
  while (pos + fenceLen < source.length && source[pos + fenceLen] === fenceChar) {
    fenceLen += 1;
  }
  if (fenceLen < 3) return -1;
  const firstLineEnd = source.indexOf('\n', pos + fenceLen);
  if (firstLineEnd < 0) return source.length;
  // Backtick info strings cannot contain backticks in CommonMark.
  if (fenceChar === '`' && source.slice(pos + fenceLen, firstLineEnd).includes('`')) return -1;

  let lineStart = firstLineEnd + 1;
  while (lineStart < source.length) {
    const nextNewline = source.indexOf('\n', lineStart);
    const lineEnd = nextNewline < 0 ? source.length : nextNewline;
    const line = source.slice(lineStart, lineEnd);
    let idx = 0;
    while (idx < line.length && line[idx] === ' ' && idx < 3) idx += 1;
    let run = 0;
    while (idx + run < line.length && line[idx + run] === fenceChar) run += 1;
    if (run >= fenceLen && line.slice(idx + run).trim() === '') {
      return nextNewline < 0 ? source.length : nextNewline + 1;
    }
    if (nextNewline < 0) break;
    lineStart = nextNewline + 1;
  }
  return source.length;
}

/** Matches an inline code span starting at `start` (`source[start] === '`'`). Returns end index or -1. */
function scanInlineCode(source: string, start: number): number {
  let ticks = 0;
  while (start + ticks < source.length && source[start + ticks] === '`') ticks += 1;
  let pos = start + ticks;
  while (pos < source.length) {
    if (source[pos] === '`') {
      let run = 0;
      while (pos + run < source.length && source[pos + run] === '`') run += 1;
      if (run === ticks) return pos + run;
      pos += run;
      continue;
    }
    pos += 1;
  }
  return -1;
}

/** Matches `$$...$$` starting at `start` (`source.startsWith('$$', start)`). */
function scanDisplayMath(
  source: string,
  start: number,
): { end: number; latex: string; raw: string } | undefined {
  let pos = start + 2;
  while (pos < source.length - 1) {
    if (source[pos] === '\\') {
      pos += 2;
      continue;
    }
    if (source[pos] === '$' && source[pos + 1] === '$') {
      const inner = source.slice(start + 2, pos).trim();
      if (inner !== '' && inner.length <= MAX_LATEX_CHARS) {
        return { end: pos + 2, latex: inner, raw: source.slice(start, pos + 2) };
      }
      return undefined;
    }
    pos += 1;
  }
  return undefined;
}

/** Matches inline `$...$` starting at `start` (`source[start] === '$'`). */
function scanInlineMath(
  source: string,
  start: number,
): { end: number; latex: string; raw: string } | undefined {
  const before = start > 0 ? source[start - 1] : undefined;
  const first = source[start + 1];
  if (before === '\\' || before === '$' || isWordChar(before)) return undefined;
  if (first === undefined || first === '$' || first === '\n' || isWhitespace(first)) {
    return undefined;
  }
  let pos = start + 1;
  while (pos < source.length) {
    const ch = source[pos];
    if (ch === '\n') return undefined;
    if (ch === '\\') {
      pos += 2;
      continue;
    }
    if (ch === '$') {
      const prev = source[pos - 1];
      const after = source[pos + 1];
      if (isWhitespace(prev) || after === '$' || isWordChar(after)) return undefined;
      const inner = source.slice(start + 1, pos);
      if (inner === '' || inner.length > MAX_LATEX_CHARS) return undefined;
      return { end: pos + 1, latex: inner, raw: source.slice(start, pos + 1) };
    }
    pos += 1;
  }
  return undefined;
}

/** Splits `source` into ordered text, inline math, and display math tokens. */
export function parseMathTokens(source: string): MathToken[] {
  if (!source.includes('$')) return source === '' ? [] : [{ kind: 'text', text: source }];
  const tokens: MathToken[] = [];
  let pos = 0;

  while (pos < source.length) {
    if (pos === 0 || source[pos - 1] === '\n') {
      const fenceEnd = scanFencedCode(source, pos);
      if (fenceEnd > pos) {
        pushText(tokens, source.slice(pos, fenceEnd));
        pos = fenceEnd;
        continue;
      }
    }

    const ch = source[pos];
    if (ch === '`') {
      const codeEnd = scanInlineCode(source, pos);
      if (codeEnd > pos) {
        pushText(tokens, source.slice(pos, codeEnd));
        pos = codeEnd;
        continue;
      }
    }

    if (ch === '\\' && source[pos + 1] === '$') {
      pushText(tokens, '$');
      pos += 2;
      continue;
    }

    if (ch === '$') {
      if (source[pos + 1] === '$') {
        const display = scanDisplayMath(source, pos);
        if (display) {
          tokens.push({ kind: 'display', latex: display.latex, raw: display.raw });
          pos = display.end;
          continue;
        }
        pushText(tokens, '$$');
        pos += 2;
        continue;
      }
      const inline = scanInlineMath(source, pos);
      if (inline) {
        tokens.push({ kind: 'inline', latex: inline.latex, raw: inline.raw });
        pos = inline.end;
        continue;
      }
    }

    pushText(tokens, ch ?? '');
    pos += 1;
  }

  return tokens;
}

/** Fast predicate: true only when `source` contains at least one active math token. */
export function hasMathTokens(source: string): boolean {
  if (!source.includes('$')) return false;
  return parseMathTokens(source).some((token) => token.kind !== 'text');
}
