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

/**
 * The `:::` that closes each `:::columns` of `tokens`, by the opener's index,
 * matched in one pass. An opener that nothing closes is not among them: it is
 * a line of text, and costs no reading on to the end of the text.
 */
export function columnClosers(tokens: readonly Token[]): Map<number, number> {
  const closers = new Map<number, number>();
  const open: number[] = [];
  tokens.forEach((token, index) => {
    const marker = markerText(token);
    if (marker === ':::columns') open.push(index);
    else if (marker === ':::') {
      const opener = open.pop();
      if (opener !== undefined) closers.set(opener, index);
    }
  });
  return closers;
}

/**
 * The columns of the row that opens at `tokens[start]` and that `tokens[end]`
 * closes, parted by its own `:::column`s; a row within one keeps its markers.
 */
export function columnSlices(tokens: readonly Token[], start: number, end: number): Token[][] {
  const columns: Token[][] = [[]];
  let depth = 0;
  for (const token of tokens.slice(start + 1, end)) {
    if (token.type === 'space') continue;
    const marker = markerText(token);
    if (marker === ':::column' && depth === 0) {
      columns.push([]);
      continue;
    }
    if (marker === ':::columns') depth += 1;
    else if (marker === ':::') depth -= 1;
    columns.at(-1)?.push(token);
  }
  return columns;
}

/**
 * What the row between `tokens[start]` and `tokens[end]` holds, read as blocks
 * one after another: no marker of it or of any row within it, so that a nest of
 * rows, however deep, is read in one pass. Every marker between the two is one
 * of a row within (`columnClosers` matched them), never a line of text.
 */
export function blocksOfRow(tokens: readonly Token[], start: number, end: number): Token[] {
  return tokens.slice(start + 1, end).filter((token) => {
    const marker = markerText(token);
    return marker !== ':::columns' && marker !== ':::column' && marker !== ':::';
  });
}
