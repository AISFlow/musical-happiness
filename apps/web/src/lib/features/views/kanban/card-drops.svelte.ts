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

import { cardLists, columnIdOf, listsAfterDrop, sortedIndex } from './kanban.ts';

interface Context {
  board: BoardStore;
  view: BoardView;
  selection: Selection;
  /** The cards of the view, in its order. */
  order: readonly string[];
  /** The cards each column shows. */
  lists: readonly ListOrder[];
}

/** A drop the store has yet to answer. */
interface Waiting {
  cardIds: readonly string[];
  listId: string;
  /** The cards of the column above the place it was dropped at, top to bottom. */
  above: readonly string[];
}

/** The place of a drop in its column as it is now: below the nearest of those it was dropped below. */
function placeNow(column: readonly string[], { cardIds, above }: Waiting): number {
  const carried = new Set(cardIds);
  const staying = column.filter((id) => !carried.has(id));
  const there = new Set(staying);
  const nearest = above.findLast((id) => there.has(id));
  return nearest === undefined ? 0 : staying.indexOf(nearest) + 1;
}

export class CardDrops {
  readonly #context: () => Context;
  /**
   * The drops and not the columns they left: what the store does meanwhile, taking a refused
   * one back or bringing a card in, shows at once.
   */
  #waiting = $state.raw<readonly Waiting[]>([]);

  constructor(context: () => Context) {
    this.#context = context;
  }

  get settling(): boolean {
    return this.#waiting.length > 0;
  }

  /** The columns as the store has them, with every drop it has yet to answer. */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    if (!this.settling) return groups;
    const stored = cardLists(groups);
    let lists = stored;
    for (const drop of this.#waiting) {
      const column = lists.find((list) => list.id === drop.listId)?.items ?? [];
      lists = listsAfterDrop(lists, drop.cardIds, drop.listId, placeNow(column, drop));
    }
    return groups.map((group, at) => {
      const list = lists[at];
      if (!list || list === stored[at]) return group;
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
    const staying = shown.filter((id) => !cardIds.includes(id));
    const waiting: Waiting = { cardIds, listId, above: staying.slice(0, place) };
    this.#waiting = [...this.#waiting, waiting];
    try {
      await board.dropCards({
        viewId: view.id,
        cardIds,
        ...(changeColumn ? { optionId } : {}),
        // A place among the cards the column shows: the store counts the hidden ones in.
        ...(index === undefined ? {} : { index, shown }),
      });
    } finally {
      this.#waiting = this.#waiting.filter((one) => one !== waiting);
    }
  }
}
