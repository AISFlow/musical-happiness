/**
 * Cards dropped on the columns of a board, and the columns as the drop left them while the
 * store catches up. The store moves a dropped card only once an earlier write of it was
 * answered, or the board joined; without this the card would show back where it came from
 * for that moment, and a card the keyboard dropped would lose the focus.
 */
import type { ListOrder } from '$lib/logic/drop-target.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import type { BoardView, Card } from '$lib/logic/wire.ts';
import type { CardDrop } from '$lib/state/board-parts.ts';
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

/** A drop the store has yet to answer, or one that was answered before an earlier one. */
interface Waiting {
  /** Names it, as the store was told of it. */
  drop: CardDrop;
  /**
   * Whether the store shows it, which it does before it has the answer. Never of one that waited
   * its turn: the store did it after later ones, and here it comes before them.
   */
  isStored: () => boolean;
  /** Its cards, in the order the store puts them. */
  cardIds: readonly string[];
  listId: string;
  /** The cards of the column above the place it was dropped at, top to bottom. */
  above: readonly string[];
  /**
   * The server did an earlier drop since. Its cards have the server's numbers then, and those
   * the store gave this drop's cards next to them tell nothing any more. A refusal does no such
   * thing: the store takes the refused drop back alone, and does those after it again.
   */
  overtaken?: boolean;
  answered?: boolean;
}

/**
 * The place of a drop in its column as it is now: below the nearest of those it was dropped
 * below. Not of those a `later` drop carries on: the store may have them there already.
 */
function placeNow(column: readonly string[], drop: Waiting, later: readonly Waiting[]): number {
  const staying = column.filter((id) => !drop.cardIds.includes(id));
  const goOn = new Set(later.flatMap(({ cardIds }) => cardIds));
  const there = new Set(staying.filter((id) => !goOn.has(id)));
  const nearest = drop.above.findLast((id) => there.has(id));
  return nearest === undefined ? 0 : staying.indexOf(nearest) + 1;
}

/**
 * The columns with a drop done again, its cards in the order the store put them: the answer to
 * an earlier drop may have set some of them back for a moment, and above one another.
 */
function doneAgain(
  lists: readonly ListOrder[],
  drop: Waiting,
  later: readonly Waiting[],
): readonly ListOrder[] {
  const { cardIds, listId } = drop;
  const column = lists.find((list) => list.id === listId)?.items ?? [];
  const carried = new Set(cardIds);
  const there = new Set(lists.flatMap((list) => list.items));
  const inOrder = cardIds.filter((id) => there.has(id));
  if (inOrder.length === 0) return lists;
  // Cards moved together keep the order the lists have them in: that one is made theirs first.
  const ordered = lists.map((list) =>
    list.items.some((id) => carried.has(id))
      ? { ...list, items: list.items.map((id) => (carried.has(id) ? (inOrder.shift() ?? id) : id)) }
      : list,
  );
  return listsAfterDrop(ordered, cardIds, listId, placeNow(column, drop, later));
}

/**
 * Whether the server did a drop and the card is not where it was dropped: one that advances its
 * own due date goes back to "To do" when it is done, and others may have moved it since.
 */
function isElsewhere(stored: readonly ListOrder[], drop: Waiting, id: string): boolean {
  if (!drop.answered || !drop.cardIds.includes(id)) return false;
  return !stored.find((list) => list.id === drop.listId)?.items.includes(id);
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

  /**
   * The columns as the store has them, with the first drop it does not show yet and every one
   * after it. Those it shows are not put there again: the cards they were dropped below may have
   * been moved since. Nor is a card the server answered a drop of and has in another column: not
   * by that drop, nor by one before it.
   */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    const first = this.#waiting.findIndex(
      ({ answered, overtaken, isStored }) => !answered && (overtaken || !isStored()),
    );
    if (first === -1) return groups;
    const stored = cardLists(groups);
    const missing = this.#waiting.slice(first);
    let lists: readonly ListOrder[] = stored;
    for (const [at, drop] of missing.entries()) {
      const cardIds = drop.cardIds.filter(
        (id) => !missing.slice(at).some((one) => isElsewhere(stored, one, id)),
      );
      lists = doneAgain(lists, { ...drop, cardIds }, missing.slice(at + 1));
    }
    if (lists === stored) return groups;
    return groups.map((group, at) => {
      const list = lists[at];
      if (!list || list === stored[at]) return group;
      return { ...group, cards: list.items.flatMap((id) => cardById.get(id) ?? []) };
    });
  }

  /**
   * A drop was answered. One the server did stays until every one before it was answered: those
   * are done again without it otherwise, below a card it carried on. A refused one goes, as one
   * that moved nothing does.
   */
  #answer(drop: CardDrop, accepted: boolean): void {
    const at = this.#waiting.findIndex((one) => one.drop === drop);
    const left = this.#waiting.flatMap((one, no) => {
      if (no === at) return accepted ? { ...one, answered: true } : [];
      return accepted && no > at ? { ...one, overtaken: true } : one;
    });
    const first = left.findIndex(({ answered }) => !answered);
    this.#waiting = first === -1 ? [] : left.slice(first);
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
    // The store puts them in the order of the board, whatever order they were chosen in.
    const inOrder = [
      ...order.filter((id) => cardIds.includes(id)),
      ...cardIds.filter((id) => !order.includes(id)),
    ];
    const drop: CardDrop = {
      viewId: view.id,
      cardIds,
      ...(changeColumn ? { optionId } : {}),
      // A place among the cards the column shows: the store counts the hidden ones in.
      ...(index === undefined ? {} : { index, shown }),
    };
    let waits = true;
    const isStored = (): boolean => !waits && board.showsDrop(drop);
    const above = staying.slice(0, place);
    this.#waiting = [...this.#waiting, { drop, isStored, cardIds: inOrder, listId, above }];
    let accepted = false;
    try {
      const answered = board.dropCards(drop);
      waits = !board.showsDrop(drop);
      accepted = await answered;
    } finally {
      this.#answer(drop, accepted);
    }
  }
}
