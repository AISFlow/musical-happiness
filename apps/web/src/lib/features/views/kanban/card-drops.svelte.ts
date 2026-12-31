/**
 * Cards dropped on the columns of a board, and the columns as the drop left them while the
 * store catches up. The store moves a dropped card only once an earlier write of it was
 * answered, or the board joined; without this the card would show back where it came from
 * for that moment, and a card the keyboard dropped would lose the focus.
 */
import type { ListOrder } from '$lib/logic/drop-target.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import type { Selection } from '../selection.svelte.ts';

import { columnIdOf, listsAfterDrop, sortedIndex } from './kanban.ts';

interface Context {
  board: BoardStore;
  view: BoardView;
  selection: Selection;
  /** The cards of the view, in its order. */
  order: readonly string[];
  /** The cards each column shows. */
  lists: readonly ListOrder[];
}

export class CardDrops {
  readonly #context: () => Context;
  /** The columns as the last drop left them; none once the store has answered every one. */
  #left = $state.raw<readonly ListOrder[] | undefined>(undefined);
  /** How many drops the store has yet to answer. */
  #under = 0;

  constructor(context: () => Context) {
    this.#context = context;
  }

  get settling(): boolean {
    return this.#left !== undefined;
  }

  /** The columns with the cards the drops under way gave them. */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    if (!this.#left) return groups;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- read here, never changed
    const left = new Map(this.#left.map(({ id, items }) => [id, items]));
    return groups.map((group) => {
      const items = left.get(columnIdOf(group.option.id));
      return items ? { ...group, cards: items.flatMap((id) => cardById.get(id) ?? []) } : group;
    });
  }

  /** Cards go to a column, at a place among the cards it shows or where the view's order puts them. */
  async drop(
    cardIds: readonly string[],
    optionId: string,
    index: number | undefined,
    changeColumn: boolean,
  ): Promise<void> {
    const { board, view, selection, order, lists } = this.#context();
    const listId = columnIdOf(optionId);
    const shown = lists.find((list) => list.id === listId)?.items ?? [];
    if (cardIds.some((id) => selection.has(id))) selection.clear();
    const place = index ?? sortedIndex(order, shown, cardIds[0] ?? '', cardIds);
    this.#left = listsAfterDrop(lists, cardIds, listId, place);
    this.#under += 1;
    try {
      await board.dropCards({
        viewId: view.id,
        cardIds,
        ...(changeColumn ? { optionId } : {}),
        // A place among the cards the column shows: the store counts the hidden ones in.
        ...(index === undefined ? {} : { index, shown }),
      });
    } finally {
      // An earlier drop may wait on still, whose cards the last one's columns have as well.
      if (--this.#under === 0) this.#left = undefined;
    }
  }
}
