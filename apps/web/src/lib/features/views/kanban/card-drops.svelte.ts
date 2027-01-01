/**
 * Cards dropped on the columns of a board, and the columns as the drop left them while the
 * store catches up. The store moves a dropped card only once an earlier write of it was
 * answered, or the board joined; without this the card would show back where it came from
 * for that moment, and a card the keyboard dropped would lose the focus.
 */
import type { ListOrder } from '$lib/logic/drop-target.ts';
import type { BoardGroup } from '$lib/logic/group.ts';
import { cardPlace, type BoardView, type Card } from '$lib/logic/wire.ts';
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

/** A card a drop carries, with every spot the store had it at before that drop (`spotOf`). */
interface Carried {
  id: string;
  before: readonly string[];
}

/** A drop the store has yet to answer. */
interface Waiting {
  /** Names it: a later drop that takes a card over replaces the rest of it. */
  key: symbol;
  cards: readonly Carried[];
  /** The property the board was grouped by. */
  groupBy: string | undefined;
  listId: string;
  /** The cards of the column above the place it was dropped at, top to bottom. */
  above: readonly string[];
}

/** Where the store has a card: its column and its place in the board's order. A drop changes one or both. */
const spotOf = (card: Card, groupBy: string | undefined): string =>
  JSON.stringify([groupBy && card.fields.properties[groupBy], cardPlace(card)]);

/**
 * Whether the store shows a drop already, which it does before it has the answer. Asked of
 * the cards it has now: one that takes another drop back may take this one with it.
 */
const isStored = ({ cards, groupBy }: Waiting, cardById: ReadonlyMap<string, Card>): boolean =>
  cards.every(({ id, before }) => {
    const card = cardById.get(id);
    return !card || !before.includes(spotOf(card, groupBy));
  });

/** The drop without the cards a later one carries on: those are where the later one has them. */
const without = (drop: Waiting, cardIds: readonly string[]): Waiting => ({
  ...drop,
  cards: drop.cards.filter(({ id }) => !cardIds.includes(id)),
});

/** Where the store has the cards of a drop now, in their order; none for one that is gone. */
const spotsOf = ({ cards, groupBy }: Waiting, board: BoardStore): (string | undefined)[] =>
  cards.map(({ id }) => {
    const card = board.card(id);
    return card && spotOf(card, groupBy);
  });

/**
 * The drop after another that may have numbered the whole board anew, for want of room: a card
 * the store had not moved yet, at one of its spots till then (`was`), is still where it was.
 */
function renumbered(
  drop: Waiting,
  was: readonly (string | undefined)[],
  board: BoardStore,
): Waiting {
  const now = spotsOf(drop, board);
  const cards = drop.cards.map(({ id, before }, at): Carried => {
    const [old, spot] = [was[at], now[at]];
    const waits = old !== undefined && spot !== undefined && before.includes(old);
    return { id, before: waits ? [...before, spot] : before };
  });
  return { ...drop, cards };
}

/** The place of a drop in its column as it is now: below the nearest of those it was dropped below. */
function placeNow(column: readonly string[], { cards, above }: Waiting): number {
  const carried = new Set(cards.map(({ id }) => id));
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

  /**
   * The columns as the store has them, with every drop it does not show yet. One it shows is
   * not put there again: the cards it was dropped below may have been moved since.
   */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    const missing = this.#waiting.filter((drop) => !isStored(drop, cardById));
    if (missing.length === 0) return groups;
    const stored = cardLists(groups);
    let lists = stored;
    for (const drop of missing) {
      const column = lists.find((list) => list.id === drop.listId)?.items ?? [];
      const carried = drop.cards.map(({ id }) => id);
      lists = listsAfterDrop(lists, carried, drop.listId, placeNow(column, drop));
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
    const groupBy = board.groupingOf(view)?.id;
    const cards = cardIds.map((id): Carried => {
      const earlier = this.#waiting.flatMap((one) => one.cards.filter((card) => card.id === id));
      const card = board.card(id);
      const now = card ? [spotOf(card, groupBy)] : [];
      return { id, before: [...earlier.flatMap(({ before }) => before), ...now] };
    });
    const key = Symbol('drop');
    const others = this.#waiting.map((one) => without(one, cardIds));
    const spots = others.map((one) => spotsOf(one, board));
    const mine = { key, cards, groupBy, listId, above: staying.slice(0, place) };
    this.#waiting = [...others, mine];
    try {
      const answered = board.dropCards({
        viewId: view.id,
        cardIds,
        ...(changeColumn ? { optionId } : {}),
        // A place among the cards the column shows: the store counts the hidden ones in.
        ...(index === undefined ? {} : { index, shown }),
      });
      // Most are shown by the store at once, before its answer.
      this.#waiting = [...others.map((one, at) => renumbered(one, spots[at] ?? [], board)), mine];
      await answered;
    } finally {
      this.#waiting = this.#waiting.filter((one) => one.key !== key);
    }
  }
}
