/**
 * A window on a long table: which of its rows are drawn, and the blank that
 * stands for each run of those that are not.
 *
 * A table of thousands of rows drawn whole is most of the cost of opening
 * and scrolling it. Past `WINDOW_FROM` rows a table draws those near what is
 * in sight and, wherever they are, those near the row the keyboard was in
 * last, the one being edited, the one a dragged row would land before, the
 * one whose menu is open and the card opened last, and every row being
 * dragged (column-window.ts does the same for a column of a board). The
 * heading row, the group headings, the rows that add a card and the row of
 * totals are always drawn. Each run of rows left out is one blank, inside
 * its group, as high as they would be: as high as each was when last drawn,
 * or as the rows are taken to be before then.
 *
 * A row is counted for a drag (`at`) as the drag counts it: among the rows
 * of its group that are not being dragged.
 */
import { drawnRuns, search, type Run } from '../kanban/column-window.ts';

/** A table of more rows than this is drawn in part. */
export const WINDOW_FROM = 80;

/** A group of rows, as the window needs to know it. */
export interface WindowList {
  id: string;
  /** The group has a heading row, which is always drawn. */
  header: boolean;
  /** The cards of its rows, in order. */
  rows: readonly string[];
  /** The group ends with a row that adds a card, always drawn. */
  add: boolean;
}

/** What a group draws between its heading and the row that adds a card. */
export type TablePiece =
  /**
   * The row of `rows[index]`. `at`: its place among the rows of the group
   * that are not being dragged (-1 for one that is); `rowIndex`: its
   * `aria-rowindex`.
   */
  | { kind: 'row'; index: number; at: number; rowIndex: number }
  /**
   * Stands for `rows` rows not drawn. A windowed group always has one blank
   * at either end (`start`, `end`), empty or not: were one taken out while
   * the window moves, the table would lose its height for a moment, and a
   * browser may scroll it back up.
   */
  | { kind: 'blank'; key: string; height: number; rows: number };

export interface ListLayout {
  /** The `aria-rowindex` of the group's heading, 0 for none. */
  headerIndex: number;
  pieces: TablePiece[];
  /** The `aria-rowindex` of the row that adds a card, 0 for none. */
  addIndex: number;
}

export interface TableLayout {
  lists: ListLayout[];
  /** The `aria-rowindex` of the row that adds a card to no group, 0 for none. */
  looseAddIndex: number;
  /** The `aria-rowindex` of the row of totals, the last. */
  totalsIndex: number;
  /** Every row of the table, drawn or not: its `aria-rowcount`. */
  rowCount: number;
}

/** What says where every row is. */
export interface PlaceInput {
  lists: readonly WindowList[];
  /** How high a row is: a card's by its id, a heading `group:<list>`, an adding row `add:<list>`. */
  height: (key: string) => number;
  /** Where the first group starts, down the content: under the heading row. */
  top: number;
}

export interface WindowInput extends PlaceInput {
  /** A row that adds a card to no group follows the groups. */
  looseAdd: boolean;
  /**
   * Draws only some rows. Otherwise every row is drawn and there are no
   * blanks: a short table stays as it always was.
   */
  windowed: boolean;
  /** The rows within this band of the content (in pixels, from its top) are drawn. */
  from: number;
  to: number;
  /** Cards whose rows are drawn, with the `NEAR` rows on either side. */
  pins: readonly (string | undefined)[];
  /** Cards being dragged: drawn, and not counted in `at`. */
  dragged: readonly string[];
}

/**
 * Where each row of a group starts, down the content, and after them where the last ends. A
 * scroll changes none of it: it is worked out anew only when a row or a height is another.
 */
export type RowTops = readonly number[];

export function rowTops({ lists, height, top }: PlaceInput): RowTops[] {
  let y = top;
  return lists.map((list) => {
    if (list.header) y += height(`group:${list.id}`);
    const tops = [y];
    for (const cardId of list.rows) {
      y += height(cardId);
      tops.push(y);
    }
    if (list.add) y += height(`add:${list.id}`);
    return tops;
  });
}

const placesFound = new WeakMap<readonly string[], ReadonlyMap<string, number>>();

/** Where each card stands in `rows`, found once for as long as they are the same array. */
function placesIn(rows: readonly string[]): ReadonlyMap<string, number> {
  const known = placesFound.get(rows);
  if (known) return known;
  const places = new Map(rows.map((cardId, index) => [cardId, index]));
  placesFound.set(rows, places);
  return places;
}

/** The runs of a group's rows that are drawn: those between `from` and `to`, and those near `pins`. */
function runsOf(tops: RowTops, from: number, to: number, pins: readonly number[]): Run[] {
  const count = tops.length - 1;
  const first = search(count, (index) => (tops[index + 1] ?? 0) > from);
  const end = search(count, (index) => (tops[index] ?? 0) >= to);
  return drawnRuns(count, { first, end: Math.max(first, end) }, pins);
}

/**
 * The pieces of one group: its rows drawn, and blanks for the runs of the others. `dragged`: the
 * places of the rows being dragged, from the top.
 */
function piecesOf(
  tops: RowTops,
  runs: readonly Run[] | undefined,
  dragged: readonly number[],
  firstIndex: number,
): TablePiece[] {
  const count = tops.length - 1;
  const pieces: TablePiece[] = [];
  const blank = (key: string, first: number, end: number): void => {
    const height = (tops[end] ?? 0) - (tops[first] ?? 0);
    pieces.push({ kind: 'blank', key, height, rows: end - first });
  };
  let next = 0;
  let above = 0;
  for (const { first, end } of runs ?? [{ first: 0, end: count }]) {
    if (runs && pieces.length === 0) blank('start', 0, first);
    else if (first > next) blank(String(next), next, first);
    for (let index = first; index < end; index += 1) {
      while ((dragged[above] ?? count) < index) above += 1;
      const at = dragged[above] === index ? -1 : index - above;
      pieces.push({ kind: 'row', index, at, rowIndex: firstIndex + index });
    }
    next = end;
  }
  if (!runs) return pieces;
  if (pieces.length === 0) {
    blank('start', 0, count);
    next = count;
  }
  blank('end', next, count);
  return pieces;
}

/**
 * What the table draws: for each group its pieces, and where each row stands among all of them.
 * `tops`: where the rows are, where that is known from before.
 */
export function tableLayout(input: WindowInput, tops = rowTops(input)): TableLayout {
  // The heading row is the first row of the grid.
  let rowIndex = 2;
  const lists = input.lists.map((list, at): ListLayout => {
    const headerIndex = list.header ? rowIndex : 0;
    if (list.header) rowIndex += 1;
    const places = placesIn(list.rows);
    const placesOf = (cardIds: readonly (string | undefined)[]): number[] =>
      cardIds.flatMap((cardId) => (cardId === undefined ? [] : (places.get(cardId) ?? [])));
    const dragged = placesOf(input.dragged).sort((one, other) => one - other);
    const rows = tops[at] ?? [0];
    const runs = input.windowed
      ? runsOf(rows, input.from, input.to, [...placesOf(input.pins), ...dragged])
      : undefined;
    const pieces = piecesOf(rows, runs, dragged, rowIndex);
    rowIndex += list.rows.length;
    const addIndex = list.add ? rowIndex : 0;
    if (list.add) rowIndex += 1;
    return { headerIndex, pieces, addIndex };
  });
  const looseAddIndex = input.looseAdd ? rowIndex : 0;
  if (input.looseAdd) rowIndex += 1;
  return { lists, looseAddIndex, totalsIndex: rowIndex, rowCount: rowIndex };
}

/**
 * The band of the content to draw, kept while what is in sight stays half a
 * screen inside it, and otherwise a screen above what is in sight and one
 * below: the window moves every half screen of scrolling, not every pixel.
 */
export function bandFor(
  band: { from: number; to: number } | undefined,
  scrollTop: number,
  viewHeight: number,
): { from: number; to: number } {
  // jsdom lays nothing out: a screen is taken to be 800 pixels there.
  const screen = viewHeight || 800;
  const margin = screen / 2;
  if (band && scrollTop - margin >= band.from && scrollTop + screen + margin <= band.to)
    return band;
  return { from: scrollTop - screen, to: scrollTop + 2 * screen };
}
