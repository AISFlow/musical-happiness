/**
 * What of a sheet lies in the window of a pane (`xlsx-pane.ts`): its rows and columns,
 * its merged ranges, and how much of them one drawing walks at most.
 */
import type { Axis } from './xlsx-axis.ts';
import type { Sheet } from './xlsx-protocol.ts';

export const ROW_WALK = 2_000;
export const CELL_BUDGET = 8_000;
export const LINE_BUDGET = 1_000;
export const MERGE_BUDGET = 500;

/** The window a pane shows: its box in the view, the indices it may show, and where along the sheet it starts. */
export interface Window {
  left: number;
  top: number;
  width: number;
  height: number;
  /** The rows and columns it may show: from the first to before the second. */
  rows: [number, number];
  columns: [number, number];
  /** Where the pane's top and left edges lie along the sheet, in pixels at the zoom. */
  y: number;
  x: number;
}

/** What one drawing of every pane may still make. */
export interface Budget {
  cells: number;
}

/** A merged range: first row, first column, last row, last column. */
export type Range = [number, number, number, number];

/** The first index of a sorted array at which the value is at least `value`, within `[low, high)`. */
export function lowerBound(
  array: ArrayLike<number>,
  value: number,
  low = 0,
  high = array.length,
): number {
  let from = low;
  let to = high;
  while (from < to) {
    const middle = (from + to) >> 1;
    if ((array[middle] ?? 0) < value) from = middle + 1;
    else to = middle;
  }
  return from;
}

/** Whether a merged range of `merges` covers the cell. */
export const covers = (merges: readonly Range[], row: number, column: number): boolean =>
  merges.some(
    ([top, left, bottom, right]) =>
      row >= top && row <= bottom && column >= left && column <= right,
  );

/** The rows of some size in the window, in order, at most `ROW_WALK` of them. */
export function rowsInView(axis: Axis, window: Window, zoom: number): number[] {
  const first = Math.max(window.rows[0], axis.indexAt(window.y / zoom));
  const last = Math.min(window.rows[1] - 1, axis.indexAt((window.y + window.height) / zoom));
  const rows: number[] = [];
  for (let row = first; row <= last && rows.length < ROW_WALK; row = axis.next(row)) {
    if (axis.size(row) > 0) rows.push(row);
  }
  return rows;
}

/** The first and the last column in the window. */
export function columnsInView(axis: Axis, window: Window, zoom: number): [number, number] {
  const first = axis.indexAt(window.x / zoom);
  const last = axis.indexAt((window.x + window.width) / zoom);
  return [Math.max(first, window.columns[0]), Math.min(last, window.columns[1] - 1)];
}

/** The merged ranges that reach into the rows and columns in view, at most `MERGE_BUDGET`. */
export function mergesInView(
  merges: Sheet['merges'],
  rows: readonly number[],
  [first, last]: [number, number],
): Range[] {
  const found: Range[] = [];
  const top = rows[0];
  const bottom = rows.at(-1);
  if (top === undefined || bottom === undefined) return found;
  for (let at = 0; at + 3 < merges.length && found.length < MERGE_BUDGET; at += 4) {
    const range: Range = [
      merges[at] ?? 0,
      merges[at + 1] ?? 0,
      merges[at + 2] ?? 0,
      merges[at + 3] ?? 0,
    ];
    if (range[0] <= bottom && range[2] >= top && range[1] <= last && range[3] >= first) {
      found.push(range);
    }
  }
  return found;
}
