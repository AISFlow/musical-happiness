/**
 * Container-directive syntax for multi-column layouts in Markdown (`markdown.ts`
 * and `markdown-source.ts`):
 *
 * ```markdown
 * :::columns
 *
 * First column blocks
 *
 * :::column
 *
 * Second column blocks
 *
 * :::
 * ```
 *
 * Each marker stands on its own paragraph (surrounded by blank lines), so plain
 * CommonMark readers render column contents cleanly without HTML tags.
 */
import type { Token, Tokens } from 'marked';

function markerText(token: Token): string | undefined {
  if (token.type === 'paragraph') return (token as Tokens.Paragraph).text.trim();
  return undefined;
}

/** Whether `token` opens a `:::columns` block. */
export function opensColumns(token: Token): boolean {
  return markerText(token) === ':::columns';
}

/**
 * Slices `tokens` starting at `:::columns` (`start`) into column token lists
 * separated by `:::column` up to the matching `:::`. Without one (`closed`
 * false) there is no row: a text that only names the marker keeps it as a line
 * of its own, and what follows is read as it stands.
 */
export function columnsRun(
  tokens: readonly Token[],
  start: number,
): { endIndex: number; columns: Token[][]; closed: boolean } {
  const columns: Token[][] = [[]];
  let depth = 0;
  let index = start + 1;
  for (; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (!token) continue;
    if (token.type === 'space') continue;
    const marker = markerText(token);
    if (marker === ':::columns') {
      depth += 1;
      columns.at(-1)?.push(token);
      continue;
    }
    if (marker === ':::') {
      if (depth === 0) return { endIndex: index, columns, closed: true };
      depth -= 1;
      columns.at(-1)?.push(token);
      continue;
    }
    if (marker === ':::column' && depth === 0) {
      columns.push([]);
      continue;
    }
    columns.at(-1)?.push(token);
  }
  return { endIndex: Math.max(start, tokens.length - 1), columns, closed: false };
}
