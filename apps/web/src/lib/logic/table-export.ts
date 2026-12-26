/**
 * The cards of a view as a table a reader pastes elsewhere: CSV for a
 * spreadsheet, a Markdown table for a document or a chat.
 *
 * The CSV is the one a file of the view holds (csv.ts: RFC 4180, a text a
 * spreadsheet would run as a formula written after an apostrophe) without the
 * byte order mark, which a paste would put into the first cell, and with each
 * text on one line. A spreadsheet reads a paste by its tabs and line breaks,
 * whatever quotes they stand in: what follows one inside a text would be a cell
 * of its own, and run where it starts like a formula. The Markdown is
 * a GitHub table: the marks in a text are escaped (view-markdown.ts), a line
 * break is a `<br>`, and a column of numbers stands to the right.
 */
import { csvCell } from './csv.ts';
import type { ExportCell } from './properties.ts';
import { markdownText } from './view-markdown.ts';
import { viewRows, type RowsBoard, type RowWords } from './view-rows.ts';
import { viewQuery, type BoardView, type Card, type PropertyTemplate } from './wire.ts';

export type TableFormat = 'csv' | 'markdown';

type Rows = readonly (readonly ExportCell[])[];

/** What a paste is cut into cells at. */
const CELL_BREAKS = /[\t\r\n\v\f\u0085\u2028\u2029]+/g;

/** The rows as CSV for the clipboard: lines between CRLF, no mark before them and no line after. */
export function clipboardCsv(rows: Rows): string {
  // On one line before it is guarded: what a break at its start hid is then what it starts with.
  const cellText = (cell: ExportCell): string =>
    csvCell(typeof cell === 'string' ? cell.replace(CELL_BREAKS, ' ') : cell);
  return rows.map((row) => row.map(cellText).join(',')).join('\r\n');
}

function markdownCell(cell: ExportCell): string {
  if (typeof cell === 'number') return Number.isFinite(cell) ? String(cell) : '';
  return markdownText(cell, '<br>');
}

/** Whether what the column holds under its heading is numbers, and at least one. */
function isNumeric(rows: Rows, column: number): boolean {
  const cells = rows.flatMap((row) => (row[column] === '' ? [] : [row[column]]));
  return cells.length > 0 && cells.every((cell) => typeof cell === 'number');
}

/** The rows as a Markdown table, the first of them its heading. */
export function markdownTable(rows: Rows): string {
  const [heading, ...body] = rows;
  if (!heading) return '';
  const line = (cells: readonly string[]): string => `| ${cells.join(' | ')} |`;
  return [
    line(heading.map(markdownCell)),
    line(heading.map((_, column) => (isNumeric(body, column) ? '---:' : '---'))),
    ...body.map((row) => line(row.map(markdownCell))),
  ].join('\n');
}

const WRITERS: Record<TableFormat, (rows: Rows) => string> = {
  csv: clipboardCsv,
  markdown: markdownTable,
};

/** The properties in the order the view shows them, which is a table's order of columns. */
function inShownOrder(
  templates: readonly PropertyTemplate[],
  shownProperties: readonly string[],
): PropertyTemplate[] {
  const placeOf = (template: PropertyTemplate): number => {
    const place = shownProperties.indexOf(template.id);
    return place === -1 ? shownProperties.length : place;
  };
  return [...templates].sort((one, other) => placeOf(one) - placeOf(other));
}

/** `cards` as a table of the properties `view` shows, in the order it shows them. */
export async function viewTableText(
  board: RowsBoard,
  view: BoardView,
  cards: readonly Card[],
  words: RowWords,
  format: TableFormat,
): Promise<string> {
  const templates = inShownOrder(
    board.board?.cardProperties ?? [],
    viewQuery(view).shownProperties,
  );
  return WRITERS[format](await viewRows(board, view, cards, words, templates));
}
