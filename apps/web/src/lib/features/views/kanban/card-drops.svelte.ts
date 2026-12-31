/**
 * Cards dropped on the columns of a board, and the columns as the drop left them while the
 * store catches up. The store changes the place of a dropped card first and its column once
 * that was answered; without this the card would show back where it came from for that
 * moment, and a card the keyboard dropped would lose the focus.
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
  /** The columns as a drop left them; none once the store has answered. */
  #left = $state.raw<readonly ListOrder[] | undefined>(undefined);

  constructor(context: () => Context) {
    this.#context = context;
  }

  get settling(): boolean {
    return this.#left !== undefined;
  }

  /** The columns with the cards the drop under way gave them. */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    const left = this.#left;
    if (!left) return groups;
    return groups.map((group) => {
      const list = left.find((one) => one.id === columnIdOf(group.option.id));
      if (!list) return group;
      return { ...group, cards: list.items.flatMap((id) => cardById.get(id) ?? []) };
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
    try {
      await board.dropCards({
        viewId: view.id,
        cardIds,
        ...(changeColumn ? { optionId } : {}),
        // A place among the cards the column shows: the store counts the hidden ones in.
        ...(index === undefined ? {} : { index, shown }),
      });
    } finally {
      this.#left = undefined;
    }
  }
}
