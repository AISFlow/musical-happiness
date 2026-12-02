/**
 * Normalizes LLM-generated self-check quiz Markdown so every `<details>` block
 * parses cleanly into independent Tiptap `details` + `detailsSummary` +
 * `detailsContent` nodes (`markdown.ts`), even when the model wraps output in an
 * outer code fence or omits blank lines between adjacent `<details>` blocks.
 */

interface Fence {
  ch: string;
  len: number;
}

interface OutLine {
  text: string;
  fenced: boolean;
}

type LineSegment = { kind: 'text' | 'code' | 'summary'; text: string };

const FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})(.*)$/;
const FENCE_CLOSE = /^ {0,3}(`{3,}|~{3,})[ \t]*$/;
const DETAILS_OPEN_LINE = /^ {0,3}<details(?:\s[^>]*)?>/i;
const DETAILS_OPEN_ANY = /<details(?:\s[^>]*)?>/gi;
const DETAILS_CLOSE_LINE = /^ {0,3}<\/details\s*>$/i;
const ATX_HEADING_OR_HR = /^ {0,3}(?:#{1,6}(?:[ \t]+.*|[ \t]*)|(?:[-*_][ \t]*){3,})$/;
const SUMMARY_OPEN_AT = /^<summary(?:\s[^>]*)?>/i;
const SUMMARY_CLOSE_AT = /^<\/summary\s*>/i;
const SUMMARY_CLOSE_END = /(?<=(?:^|[^\\])(?:\\\\)*)<\/summary\s*>[ \t]*$/i;
const INLINE_TAG = /<details(?:\s[^>]*)?>|<\/details\s*>|<\/summary\s*>/gi;

function trimBlankLines(text: string): string {
  let start = 0;
  let lineStart = 0;
  while (start < text.length) {
    const ch = text[start];
    if (ch === ' ' || ch === '\t') {
      start += 1;
    } else if (ch === '\n') {
      start += 1;
      lineStart = start;
    } else {
      break;
    }
  }
  if (start >= text.length) return '';
  let end = text.length;
  let lineEnd = text.length;
  while (end > lineStart) {
    const ch = text[end - 1];
    if (ch === ' ' || ch === '\t') {
      end -= 1;
    } else if (ch === '\n') {
      end -= 1;
      lineEnd = end;
    } else {
      break;
    }
  }
  return text.slice(lineStart, lineEnd);
}

/** CommonMark §2.2 / §4.4: non-blank line indented by at least 4 columns (tabs expand to 4). */
function hasCodeIndent(line: string): boolean {
  if (line.trim() === '') return false;
  let col = 0;
  for (let i = 0; i < line.length && col < 4; i += 1) {
    const ch = line[i];
    if (ch === ' ') col += 1;
    else if (ch === '\t') col += 4 - (col % 4);
    else return false;
  }
  return col >= 4;
}

function findBlankRunEnd(lines: readonly string[], start: number): number {
  let end = start;
  while (end < lines.length && (lines[end] ?? '').trim() === '') end += 1;
  return end;
}

function lineHasActiveDetails(line: string): boolean {
  if (!/<details\b/i.test(line)) return false;
  for (const seg of tokenizeLine(line)) {
    if (seg.kind !== 'text') continue;
    DETAILS_OPEN_ANY.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = DETAILS_OPEN_ANY.exec(seg.text)) !== null) {
      if (!isEscaped(seg.text, match.index)) return true;
    }
  }
  return false;
}

function hasActiveDetailsOutsideCode(text: string): boolean {
  const lines = text.split('\n');
  let fence: Fence | undefined;
  let inIndentedCode = false;
  let inParagraph = false;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i] ?? '';
    if (fence !== undefined) {
      if (isFenceCloser(line, fence)) fence = undefined;
      continue;
    }
    if (inIndentedCode) {
      if (line.trim() === '') {
        const runEnd = findBlankRunEnd(lines, i + 1);
        if (runEnd < lines.length && hasCodeIndent(lines[runEnd] ?? '')) {
          i = runEnd;
        } else {
          inIndentedCode = false;
          i = runEnd - 1;
        }
        continue;
      }
      if (hasCodeIndent(line)) continue;
      inIndentedCode = false;
    }
    const opener = parseFenceOpener(line);
    if (opener !== undefined) {
      fence = opener;
      inParagraph = false;
      continue;
    }
    if (line.trim() === '') {
      inParagraph = false;
      continue;
    }
    if (hasCodeIndent(line) && !inParagraph) {
      inIndentedCode = true;
      continue;
    }
    if (lineHasActiveDetails(line)) return true;
    inParagraph = !ATX_HEADING_OR_HR.test(line);
  }
  return false;
}

function parseFenceOpener(line: string): Fence | undefined {
  const match = FENCE_OPEN.exec(line);
  if (!match?.[1]) return undefined;
  const marker = match[1];
  const ch = marker[0] ?? '';
  const info = match[2] ?? '';
  // CommonMark §4.5: info strings for backtick code blocks cannot contain backticks.
  if (ch === '`' && info.includes('`')) return undefined;
  return { ch, len: marker.length };
}

function isFenceCloser(line: string, fence: Fence): boolean {
  const match = FENCE_CLOSE.exec(line);
  if (!match?.[1]) return false;
  const marker = match[1];
  return marker.startsWith(fence.ch) && marker.length >= fence.len;
}

function unwrapOuterFence(text: string): string {
  const lines = text.split('\n');
  if (lines.length < 2) return text;
  const outer = parseFenceOpener(lines[0] ?? '');
  if (!outer) return text;

  const stack: Fence[] = [outer];
  for (let i = 1; i < lines.length; i += 1) {
    const line = lines[i] ?? '';
    const top = stack.at(-1);
    if (!top) return text;
    if (isFenceCloser(line, top)) {
      stack.pop();
      if (stack.length === 0 && i < lines.length - 1) return text;
      continue;
    }
    const nested = parseFenceOpener(line);
    if (nested) stack.push(nested);
  }

  if (stack.length !== 0) return text;
  const inner = trimBlankLines(lines.slice(1, -1).join('\n'));
  return hasActiveDetailsOutsideCode(inner) ? inner : text;
}

function isEscaped(text: string, index: number): boolean {
  let slashes = 0;
  for (let i = index - 1; i >= 0 && text[i] === '\\'; i -= 1) slashes += 1;
  return slashes % 2 === 1;
}

function findCodeSpanEnd(text: string, start: number): number {
  let tickLen = 0;
  while (text[start + tickLen] === '`') tickLen += 1;
  let pos = start + tickLen;
  while (pos < text.length) {
    if (text[pos] === '`') {
      let closeLen = 0;
      while (text[pos + closeLen] === '`') closeLen += 1;
      if (closeLen === tickLen) return pos + closeLen;
      pos += closeLen;
      continue;
    }
    pos += 1;
  }
  return -1;
}

function findSummaryEnd(text: string, start: number): number {
  const open = SUMMARY_OPEN_AT.exec(text.slice(start));
  if (!open) return -1;
  let pos = start + open[0].length;
  while (pos < text.length) {
    if (text[pos] === '`' && !isEscaped(text, pos)) {
      const codeEnd = findCodeSpanEnd(text, pos);
      if (codeEnd !== -1) {
        pos = codeEnd;
        continue;
      }
      while (text[pos] === '`') pos += 1;
      continue;
    }
    if (text[pos] === '<' && !isEscaped(text, pos)) {
      const close = SUMMARY_CLOSE_AT.exec(text.slice(pos));
      if (close) return pos + close[0].length;
    }
    pos += 1;
  }
  return -1;
}

function tokenizeLine(line: string): LineSegment[] {
  const segments: LineSegment[] = [];
  let plainStart = 0;
  let i = 0;

  const flushPlain = (end: number): void => {
    if (end > plainStart) segments.push({ kind: 'text', text: line.slice(plainStart, end) });
  };

  while (i < line.length) {
    if (line[i] === '`' && !isEscaped(line, i)) {
      const codeEnd = findCodeSpanEnd(line, i);
      if (codeEnd !== -1) {
        flushPlain(i);
        segments.push({ kind: 'code', text: line.slice(i, codeEnd) });
        i = codeEnd;
        plainStart = i;
        continue;
      }
      while (line[i] === '`') i += 1;
      continue;
    }
    if (line[i] === '<' && !isEscaped(line, i)) {
      const summaryEnd = findSummaryEnd(line, i);
      if (summaryEnd !== -1) {
        flushPlain(i);
        segments.push({ kind: 'summary', text: line.slice(i, summaryEnd) });
        i = summaryEnd;
        plainStart = i;
        continue;
      }
    }
    i += 1;
  }

  flushPlain(line.length);
  return segments;
}

function splitInlineDetailsTags(line: string): string[] {
  if (!/<\/?(?:details|summary)\b/i.test(line)) return [line];
  const segments = tokenizeLine(line);
  const lines: string[] = [];
  let current = '';
  let trimLeading = false;

  const flushCurrent = (): void => {
    const trimmed = current.trimEnd();
    if (trimmed !== '') lines.push(trimmed);
    current = '';
  };

  const ensureBlank = (): void => {
    if (lines.length > 0 && lines.at(-1) !== '') lines.push('');
  };

  for (const seg of segments) {
    if (seg.kind === 'code') {
      trimLeading = false;
      current += seg.text;
      continue;
    }
    if (seg.kind === 'summary') {
      flushCurrent();
      lines.push(seg.text);
      ensureBlank();
      trimLeading = true;
      continue;
    }

    INLINE_TAG.lastIndex = 0;
    let cursor = 0;
    let match: RegExpExecArray | null;
    while ((match = INLINE_TAG.exec(seg.text)) !== null) {
      if (isEscaped(seg.text, match.index)) continue;
      let before = seg.text.slice(cursor, match.index);
      if (trimLeading) before = before.replace(/^[ \t]+/, '');
      current += before;

      const tag = match[0];
      if (SUMMARY_CLOSE_AT.test(tag)) {
        current += tag;
        flushCurrent();
        ensureBlank();
      } else {
        flushCurrent();
        ensureBlank();
        lines.push(tag);
        if (DETAILS_CLOSE_LINE.test(tag)) ensureBlank();
      }
      trimLeading = true;
      cursor = match.index + tag.length;
    }

    let tail = seg.text.slice(cursor);
    if (trimLeading) {
      tail = tail.replace(/^[ \t]+/, '');
      if (tail !== '') trimLeading = false;
    }
    current += tail;
  }

  flushCurrent();
  return lines;
}

function collapseOutsideFences(entries: readonly OutLine[]): string {
  let start = 0;
  while (start < entries.length && !entries[start]?.fenced && entries[start]?.text.trim() === '') {
    start += 1;
  }
  let end = entries.length;
  while (end > start && !entries[end - 1]?.fenced && entries[end - 1]?.text.trim() === '') {
    end -= 1;
  }

  const result: string[] = [];
  let prevOutsideBlank = false;
  for (let i = start; i < end; i += 1) {
    const entry = entries[i];
    if (!entry) continue;
    if (entry.fenced) {
      prevOutsideBlank = false;
      result.push(entry.text);
      continue;
    }
    const isBlank = entry.text.trim() === '';
    if (isBlank) {
      if (!prevOutsideBlank) result.push('');
      prevOutsideBlank = true;
    } else {
      prevOutsideBlank = false;
      result.push(entry.text);
    }
  }
  return result.join('\n');
}

function appendNormalizedDetailsLine(out: OutLine[], rawLine: string): boolean {
  let inParagraph = false;
  for (const part of splitInlineDetailsTags(rawLine)) {
    if (part === '') {
      inParagraph = false;
      out.push({ text: '', fenced: false });
      continue;
    }
    const prev = out.at(-1);
    const isDetailsBoundary = DETAILS_OPEN_LINE.test(part) || DETAILS_CLOSE_LINE.test(part);
    if (isDetailsBoundary && prev !== undefined && prev.text.trim() !== '') {
      out.push({ text: '', fenced: false });
    }
    out.push({ text: part, fenced: false });
    if (SUMMARY_CLOSE_END.test(part) || DETAILS_CLOSE_LINE.test(part)) {
      out.push({ text: '', fenced: false });
      inParagraph = false;
    } else {
      inParagraph = !isDetailsBoundary && !ATX_HEADING_OR_HR.test(part);
    }
  }
  return inParagraph;
}

/**
 * Ensures `<details>` quiz blocks are unwrapped from accidental outer fences and
 * separated by blank lines outside code blocks so `readMarkdown` creates one
 * collapsible `details` node per question.
 */
export function normalizeQuizMarkdown(raw: string): string {
  const cleaned = unwrapOuterFence(trimBlankLines(raw.replace(/\r\n?/g, '\n')));
  if (!/<details(?:\s[^>]*)?>/i.test(cleaned)) return cleaned;

  const lines = cleaned.split('\n');
  const out: OutLine[] = [];
  let fence: Fence | undefined;
  let inIndentedCode = false;
  let inParagraph = false;

  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i] ?? '';
    if (fence !== undefined) {
      if (isFenceCloser(rawLine, fence)) fence = undefined;
      out.push({ text: rawLine, fenced: true });
      continue;
    }
    if (inIndentedCode) {
      if (rawLine.trim() === '') {
        const runEnd = findBlankRunEnd(lines, i + 1);
        if (runEnd < lines.length && hasCodeIndent(lines[runEnd] ?? '')) {
          for (let k = i; k < runEnd; k += 1) {
            out.push({ text: lines[k] ?? '', fenced: true });
          }
          i = runEnd - 1;
          continue;
        }
        inIndentedCode = false;
        inParagraph = false;
        out.push({ text: '', fenced: false });
        i = runEnd - 1;
        continue;
      }
      if (hasCodeIndent(rawLine)) {
        out.push({ text: rawLine, fenced: true });
        continue;
      }
      inIndentedCode = false;
    }
    const opener = parseFenceOpener(rawLine);
    if (opener !== undefined) {
      fence = opener;
      inParagraph = false;
      out.push({ text: rawLine, fenced: true });
      continue;
    }
    if (rawLine.trim() === '') {
      inParagraph = false;
      out.push({ text: '', fenced: false });
      continue;
    }
    if (hasCodeIndent(rawLine) && !inParagraph) {
      const prev = out.at(-1);
      if (prev !== undefined && prev.text.trim() !== '') out.push({ text: '', fenced: false });
      inIndentedCode = true;
      out.push({ text: rawLine, fenced: true });
      continue;
    }
    inParagraph = appendNormalizedDetailsLine(out, rawLine);
  }

  return collapseOutsideFences(out);
}
