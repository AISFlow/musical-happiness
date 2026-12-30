/**
 * A window on a long chart: which of its rows and arrows are drawn, and the
 * blank that stands for each run of rows that are not.
 *
 * Every row of a chart is as high as every other, so a row's place is its
 * number, and nothing is measured to find what is in sight. Rows are drawn by
 * the block: those near what is in sight, and wherever they are, the blocks of
 * the rows the page must not lose (the focus, a bar being dragged, a card
 * opened last). An arrow is drawn while any part of its way is near what is in
 * sight, whether or not the rows at its two ends are.
 */
import { arrowPoints, type Bar } from '$lib/logic/gantt.ts';

import type { ArrowLine } from './arrow-lines.ts';

/** How many rows stand in one block of the list, which is drawn or left out whole. */
export const BLOCK = 10;
/** A chart of more rows than this is drawn in part. */
export const WINDOW_FROM = 100;

/** A stretch down the rows (counted in rows) or across the days (in rem). */
export interface Band {
  from: number;
  to: number;
}

export type ChartPiece =
  | { kind: 'block'; at: number }
  /**
   * Stands for `rows` rows not drawn. There is always one at either end
   * (`start`, `end`), empty or not: were one taken out while the window moves,
   * the list would lose its height for a moment, and a browser may scroll it back.
   */
  | { kind: 'blank'; key: string; rows: number };

/** The list of `rows` rows: the blocks that `band` reaches and those of the rows `pins`, and blanks. */
export function chartPieces(rows: number, band: Band, pins: readonly number[]): ChartPiece[] {
  const count = Math.ceil(rows / BLOCK);
  const first = Math.max(0, Math.floor(band.from / BLOCK));
  const end = Math.min(count, Math.ceil(band.to / BLOCK));
  const drawn = new Set(pins.filter((row) => row >= 0).map((row) => Math.floor(row / BLOCK)));
  for (let at = first; at < end; at += 1) drawn.add(at);
  const blocks = [...drawn].sort((one, other) => one - other);
  let next = blocks[0] ?? 0;
  const pieces: ChartPiece[] = [{ kind: 'blank', key: 'start', rows: next * BLOCK }];
  for (const at of blocks) {
    if (at > next) {
      pieces.push({ kind: 'blank', key: `before:${String(at)}`, rows: (at - next) * BLOCK });
    }
    pieces.push({ kind: 'block', at });
    next = at + 1;
  }
  pieces.push({ kind: 'blank', key: 'end', rows: Math.max(0, rows - next * BLOCK) });
  return pieces;
}

/**
 * The arrows with a straight piece of their way within `down` (rows) and `across` (days), and
 * those `kept`. One that only goes around what is in sight is none of them, though its two bars
 * lie on either side. `down` and `across` reach half a screen past what is in sight, which
 * holds the head, the badge and the room for the pointer of any piece that comes into it.
 */
export function arrowsNear(
  arrows: readonly ArrowLine[],
  bars: ReadonlyMap<string, Bar>,
  down: Band,
  across: Band,
  kept: readonly (string | undefined)[],
): ArrowLine[] {
  return arrows.filter((arrow) => {
    if (kept.includes(arrow.key)) return true;
    const [from, to] = [bars.get(arrow.from), bars.get(arrow.to)];
    if (!from || !to) return false;
    // No piece leaves the rows of the two bars: most arrows of a long chart are told by that.
    if (Math.min(from.row, to.row) >= down.to || Math.max(from.row, to.row) + 1 <= down.from) {
      return false;
    }
    const corners = arrowPoints(from, to, Infinity, arrow.kind);
    return corners.slice(1).some(([x, y], at) => {
      const [wasX, wasY] = corners[at] ?? [x, y];
      return (
        Math.min(y, wasY) < down.to &&
        Math.max(y, wasY) >= down.from &&
        Math.min(x, wasX) < across.to &&
        Math.max(x, wasX) > across.from
      );
    });
  });
}
