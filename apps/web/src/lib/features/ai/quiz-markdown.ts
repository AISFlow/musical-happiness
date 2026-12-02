/**
 * Normalizes LLM-generated self-check quiz Markdown so every `<details>` block
 * parses cleanly into independent Tiptap `details` + `detailsSummary` +
 * `detailsContent` nodes (`markdown.ts`), even when the model wraps output in an
 * outer code fence or omits blank lines between adjacent `<details>` blocks.
 */

const OUTER_FENCE = /^ {0,3}(`{3,}|~{3,})[^\n]*\n([\s\S]*?)\n {0,3}\1[ \t]*$/;
const FENCE_LINE = /^ {0,3}(`{3,}|~{3,})/;
const DETAILS_OPEN_LINE = /^ {0,3}<details(?:\s[^>]*)?>/i;
const DETAILS_CLOSE_LINE = /^ {0,3}<\/details\s*>$/i;
const SUMMARY_SPAN = /<summary(?:\s[^>]*)?>[\s\S]*?(?<=(?:^|[^\\])(?:\\\\)*)<\/summary\s*>/i;
const SUMMARY_CLOSE_END = /(?<=(?:^|[^\\])(?:\\\\)*)<\/summary\s*>[ \t]*$/i;

function unwrapOuterFence(text: string): string {
  const match = OUTER_FENCE.exec(text);
  if (!match?.[2]) return text;
  const inner = match[2].trim();
  return /<details(?:\s[^>]*)?>/i.test(inner) ? inner : text;
}

function splitNonSummarySegment(segment: string): string {
  return segment
    .replace(/(<\/details\s*>)[ \t]*(?=<details(?:\s[^>]*)?>)/gi, '$1\n\n')
    .replace(/(?<=\S)[ \t]*((?<=(?:^|[^\\])(?:\\\\)*)<\/details\s*>)/gi, '\n\n$1')
    .replace(/((?<=(?:^|[^\\])(?:\\\\)*)<\/summary\s*>)[ \t]*(?=\S)/gi, '$1\n\n');
}

function splitInlineDetailsTags(line: string): string[] {
  if (!/<\/?(?:details|summary)\b/i.test(line)) return [line];
  const summaryMatch = SUMMARY_SPAN.exec(line);
  if (summaryMatch) {
    const before = line.slice(0, summaryMatch.index).trimEnd();
    const summary = summaryMatch[0];
    const after = line.slice(summaryMatch.index + summary.length).trimStart();
    const parts: string[] = [];
    if (before !== '') parts.push(...splitNonSummarySegment(before).split('\n'));
    parts.push(summary);
    if (after !== '') {
      parts.push('');
      parts.push(...splitNonSummarySegment(after).split('\n'));
    }
    return parts;
  }
  return splitNonSummarySegment(line).split('\n');
}

/**
 * Ensures `<details>` quiz blocks are unwrapped from accidental outer fences and
 * separated by blank lines outside code blocks so `readMarkdown` creates one
 * collapsible `details` node per question.
 */
export function normalizeQuizMarkdown(raw: string): string {
  const cleaned = unwrapOuterFence(raw.replace(/\r\n?/g, '\n').trim());
  if (!/<details(?:\s[^>]*)?>/i.test(cleaned)) return cleaned;

  const lines = cleaned.split('\n');
  const out: string[] = [];
  let fenceChar = '';
  let fenceLen = 0;

  for (const rawLine of lines) {
    const fence = FENCE_LINE.exec(rawLine);
    if (fence?.[1]) {
      const marker = fence[1];
      const ch = marker[0] ?? '';
      if (fenceChar === '') {
        fenceChar = ch;
        fenceLen = marker.length;
      } else if (ch === fenceChar && marker.length >= fenceLen && rawLine.trim() === marker) {
        fenceChar = '';
        fenceLen = 0;
      }
      out.push(rawLine);
      continue;
    }

    if (fenceChar !== '') {
      out.push(rawLine);
      continue;
    }

    for (const part of splitInlineDetailsTags(rawLine)) {
      const prev = out.at(-1);
      if (
        (DETAILS_OPEN_LINE.test(part) || DETAILS_CLOSE_LINE.test(part)) &&
        prev !== undefined &&
        prev.trim() !== ''
      ) {
        out.push('');
      }
      out.push(part);
      if (SUMMARY_CLOSE_END.test(part) || DETAILS_CLOSE_LINE.test(part)) {
        out.push('');
      }
    }
  }

  return out
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}
