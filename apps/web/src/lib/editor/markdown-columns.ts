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

/** What holds lines, a `:::` that is read as more of its last one too. Not code. */
const HOLDS_LINES = new Set(['paragraph', 'list', 'blockquote', 'table']);
/** The ends of a fence of another kind in what is written of a block, as `:::notes` and its `:::` (logic/speaker-notes.ts). */
const FENCES = /(?:^|\n)(?:[^\S\n]|>)*(?<opens>:::)[^\S\n]*[^\s:]|(?:^|[\s>]):::(?=\s|$)/g;

/** Whether such a fence is open after a block, `open` saying whether one was before it. */
function fenceAfter(token: Token, open: boolean): boolean {
  if (!HOLDS_LINES.has(token.type)) return open;
  const last = [...token.raw.matchAll(FENCES)].at(-1);
  return last ? last.groups?.opens !== undefined : open;
}

/** A row that is open, or what is around all of them (`at` is -1). */
interface OpenRow {
  readonly at: number;
  /** A fence of another kind is open in it. */
  fenced: boolean;
  /** The first `:::` that such a fence took in its last column: the row's too, where it has no other. */
  spare?: number | undefined;
}

/** The rows of `tokens` as `columnClosers` gives them, and whether a fence of another kind is open after all. */
function rowsOf(tokens: readonly Token[]): { closers: Map<number, number>; fenced: boolean } {
  const closers = new Map<number, number>();
  const rows: OpenRow[] = [{ at: -1, fenced: false }];
  tokens.forEach((token, index) => {
    const marker = markerText(token);
    const row = rows.at(-1);
    if (!row) return;
    if (marker === ':::columns') rows.push({ at: index, fenced: false });
    else if (marker === ':::column') [row.fenced, row.spare] = [false, undefined];
    else if (marker !== ':::') row.fenced = fenceAfter(token, row.fenced);
    else if (row.fenced) [row.fenced, row.spare] = [false, row.spare ?? index];
    else if (row.at >= 0) {
      closers.set(row.at, index);
      rows.pop();
    }
  });
  for (const { at, spare } of rows) if (at >= 0 && spare !== undefined) closers.set(at, spare);
  return { closers, fenced: rows[0]?.fenced ?? false };
}

/**
 * The `:::` that closes each `:::columns` of `tokens`, by the opener's index,
 * matched in one pass. An opener that nothing closes is not among them: it is
 * a line of text, and costs no reading on to the end of the text.
 *
 * A `:::` closes what was opened last, which may be another fence written in a
 * column (`:::notes`). Where that leaves a row open, it closes the row as well:
 * no fence that was closed is opened by it, whichever of them lacks its own.
 */
export function columnClosers(tokens: readonly Token[]): Map<number, number> {
  return rowsOf(tokens).closers;
}

/** What is between two markers of a row, and the second too where it closes a fence in the row as well. */
function heldBy(tokens: readonly Token[], start: number, end: number) {
  const held = tokens.slice(start + 1, end);
  const { closers, fenced } = rowsOf(held);
  const last = tokens[end];
  return { held: fenced && last ? [...held, last] : held, closers };
}

/**
 * The columns of the row that opens at `tokens[start]` and that `tokens[end]`
 * closes, parted by its own `:::column`s; a row within one keeps its markers.
 */
export function columnSlices(tokens: readonly Token[], start: number, end: number): Token[][] {
  const { held, closers } = heldBy(tokens, start, end);
  const columns: Token[][] = [[]];
  /** Where the row within that is being passed ends. */
  let within = -1;
  held.forEach((token, index) => {
    if (token.type === 'space') return;
    if (index > within) within = closers.get(index) ?? within;
    if (index > within && markerText(token) === ':::column') columns.push([]);
    else columns.at(-1)?.push(token);
  });
  return columns;
}

/**
 * What the row between `tokens[start]` and `tokens[end]` holds, read as blocks
 * one after another: no marker of it or of any row within it, so that a nest of
 * rows, however deep, is read in one pass. A `:::` that closes none of them is
 * the end of another fence, and stays.
 */
export function blocksOfRow(tokens: readonly Token[], start: number, end: number): Token[] {
  const { held, closers } = heldBy(tokens, start, end);
  const ends = new Set(closers.values());
  return held.filter((token, index) => {
    const marker = markerText(token);
    return marker !== ':::columns' && marker !== ':::column' && !ends.has(index);
  });
}
