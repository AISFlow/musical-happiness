/**
 * How the studio shows a document, as the reader sets it while the studio is
 * open: the page's width and zoom for a Word or Hangul document, the view of a
 * text file, and what the panel beside it holds.
 */

import type { Block } from './studio-package.ts';

/** A page the width of A4 (794 px), or of A4 across (1123 px). */
export type PageWidth = 'a4' | 'wide';

/** The page's width in pixels at 100%, 96 to the inch. */
export const PAGE_WIDTHS: Readonly<Record<PageWidth, number>> = { a4: 794, wide: 1123 };

/** The zooms of the page, in percent: from 80% to 150%. */
export const ZOOMS: readonly number[] = [80, 90, 100, 110, 125, 150];

/** The zoom one step from `zoom` (-1 out, 1 in); a zoom not in `ZOOMS` steps from 100%. */
export function stepZoom(zoom: number, step: -1 | 1): number {
  const at = ZOOMS.indexOf(zoom);
  const next = Math.min(ZOOMS.length - 1, Math.max(0, (at < 0 ? ZOOMS.indexOf(100) : at) + step));
  return ZOOMS[next] ?? 100;
}

/** A text file edited, edited beside how it reads, or read. */
export type TextMode = 'edit' | 'split' | 'read';

/** What the panel beside the document holds. */
export type InspectorTab = 'outline' | 'versions';

/** What the page shows in order: a paragraph, or a table of its cells' paragraphs (by index). */
export type CanvasItem =
  | { readonly kind: 'block'; readonly index: number }
  | { readonly kind: 'table'; readonly key: string; readonly rows: number[][][] };

/**
 * The paragraphs in order, those of a table's cells gathered in the table
 * where it first comes. A table is known by its part and where it starts in
 * it: two sections of a Hangul document can each have one at the same place.
 * A row or cell with no paragraph shown (an object's anchor) is drawn empty,
 * not skipped.
 */
export function canvasItems(blocks: readonly Block[]): CanvasItem[] {
  const out: CanvasItem[] = [];
  const tables: Partial<Record<string, number[][][]>> = {};
  blocks.forEach((block, index) => {
    const cell = block.cell;
    if (!cell) {
      out.push({ kind: 'block', index });
      return;
    }
    const key = `${block.part}#${String(cell.table)}`;
    let rows = tables[key];
    if (!rows) {
      rows = [];
      tables[key] = rows;
      out.push({ kind: 'table', key, rows });
    }
    const row = (rows[cell.row] ??= []);
    (row[cell.column] ??= []).push(index);
  });
  return out.map((item) =>
    item.kind === 'table'
      ? {
          ...item,
          rows: Array.from(item.rows, (row: number[][] | undefined) =>
            Array.from(row ?? [], (cell: number[] | undefined) => cell ?? []),
          ),
        }
      : item,
  );
}
