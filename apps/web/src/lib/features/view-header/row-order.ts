/** The cards of a view in the order a table has its rows, for its copies in "…" (view-export.ts). */
import { hierarchicalRows } from '$lib/logic/card-hierarchy.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

/**
 * `cards` group by group where the table is grouped, without the groups the view
 * hides, and a card's sub-cards under it. What the reader has folded is there too:
 * folding is no filter.
 */
export function inRowOrder(board: BoardStore, view: BoardView, cards: readonly Card[]): Card[] {
  const { groupBy } = view.fields;
  const isGrouped = board.board?.cardProperties.some(({ id }) => id === groupBy) ?? false;
  const lists = isGrouped
    ? board.groupsOf(view, cards, (property) => property).visible.map((group) => group.cards)
    : [cards];
  return lists.flatMap((list) => hierarchicalRows(list).map((row) => row.card));
}
