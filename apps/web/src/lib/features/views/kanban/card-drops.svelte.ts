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

/** A card a drop carries, and the spots the store has it at (`spotOf`). */
interface Carried {
  id: string;
  before: string | undefined;
  /** Where the drop put it. None while the drop waits its turn in the store. */
  after?: string | undefined;
}

/** A drop the store has yet to answer, or one that was answered before an earlier one. */
interface Waiting {
  /** Names it: another drop replaces the rest of it (`renumbered`). */
  key: symbol;
  cards: readonly Carried[];
  /** The property the board was grouped by. */
  groupBy: string | undefined;
  listId: string;
  /** The cards of the column above the place it was dropped at, top to bottom. */
  above: readonly string[];
  /**
   * An earlier drop was answered since. Its cards have the server's numbers then, or a refusal
   * brought the old ones back: where the store has this drop's cards tells nothing any more.
   */
  overtaken?: boolean;
  answered?: boolean;
}

/** Where the store has a card: its column and its place in the board's order. A drop changes one or both. */
const spotOf = (card: Card, groupBy: string | undefined): string =>
  JSON.stringify([groupBy && card.fields.properties[groupBy], cardPlace(card)]);

/**
 * Whether the store shows a drop already, which it does before it has the answer: its cards
 * are where it put them. Asked of the cards it has now: one that takes another drop back may
 * take this one with it.
 */
const isStored = (
  { cards, groupBy, overtaken }: Waiting,
  cardById: ReadonlyMap<string, Card>,
): boolean =>
  !overtaken &&
  cards.every(({ id, after }) => {
    const card = cardById.get(id);
    return !card || spotOf(card, groupBy) === after;
  });

const idsOf = ({ cards }: Waiting): string[] => cards.map(({ id }) => id);

/** Where the store has these cards now, in their order; none for one that is gone. */
const spotsOf = (
  cardIds: readonly string[],
  groupBy: string | undefined,
  board: BoardStore,
): (string | undefined)[] =>
  cardIds.map((id) => {
    const card = board.card(id);
    return card && spotOf(card, groupBy);
  });

/**
 * Whether a drop that was answered is in the store, and was not refused: its cards are in its
 * column, and not all where they were. A refusal may bring back other numbers than they had.
 */
function wasDone({ cards, groupBy, listId }: Waiting, board: BoardStore): boolean {
  const now = cards.flatMap(({ id }) => board.card(id) ?? []);
  const isIn = ({ fields }: Card): boolean => {
    const value = groupBy && fields.properties[groupBy];
    return columnIdOf(typeof value === 'string' ? value : '') === listId;
  };
  const before = new Set(cards.map((card) => card.before));
  return now.every(isIn) && now.some((card) => !before.has(spotOf(card, groupBy)));
}

/**
 * The drop after another that may have numbered the whole board anew, for want of room: a card
 * that was where the drop put it till then (`was`) still is.
 */
function renumbered(
  drop: Waiting,
  was: readonly (string | undefined)[],
  board: BoardStore,
): Waiting {
  const now = spotsOf(idsOf(drop), drop.groupBy, board);
  const cards = drop.cards.map((card, at) =>
    card.after !== undefined && card.after === was[at] ? { ...card, after: now[at] } : card,
  );
  return { ...drop, cards };
}

/**
 * The place of a drop in its column as it is now: below the nearest of those it was dropped
 * below. Not of those a `later` drop carries on: the store may have them there already.
 */
function placeNow(column: readonly string[], drop: Waiting, later: readonly Waiting[]): number {
  const carried = new Set(idsOf(drop));
  const staying = column.filter((id) => !carried.has(id));
  const goOn = new Set(later.flatMap(idsOf));
  const there = new Set(staying.filter((id) => !goOn.has(id)));
  const nearest = drop.above.findLast((id) => there.has(id));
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
   * The columns as the store has them, with the first drop it does not show yet and every one
   * after it. Those it shows are not put there again: the cards they were dropped below may have
   * been moved since.
   */
  shown(groups: BoardGroup[], cardById: ReadonlyMap<string, Card>): BoardGroup[] {
    const first = this.#waiting.findIndex((drop) => !isStored(drop, cardById));
    if (first === -1) return groups;
    const stored = cardLists(groups);
    const missing = this.#waiting.slice(first);
    let lists = stored;
    for (const [at, drop] of missing.entries()) {
      const column = lists.find((list) => list.id === drop.listId)?.items ?? [];
      lists = listsAfterDrop(
        lists,
        idsOf(drop),
        drop.listId,
        placeNow(column, drop, missing.slice(at + 1)),
      );
    }
    return groups.map((group, at) => {
      const list = lists[at];
      if (!list || list === stored[at]) return group;
      return { ...group, cards: list.items.flatMap((id) => cardById.get(id) ?? []) };
    });
  }

  /**
   * A drop was answered. It stays until every one before it was: those are done again without
   * it otherwise, below a card it carried on. A refused one goes, its cards are back.
   */
  #answer(key: symbol, board: BoardStore): void {
    const at = this.#waiting.findIndex((one) => one.key === key);
    const left = this.#waiting.flatMap((one, no) => {
      if (no > at) return { ...one, overtaken: true };
      if (no < at) return one;
      return wasDone(one, board) ? { ...one, answered: true } : [];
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
    const groupBy = board.groupingOf(view)?.id;
    const key = Symbol('drop');
    const above = staying.slice(0, place);
    const from = spotsOf(cardIds, groupBy, board);
    const cards = cardIds.map((id, at): Carried => ({ id, before: from[at] }));
    const mine: Waiting = { key, cards, groupBy, listId, above };
    const others = this.#waiting;
    const was = others.map((one) => spotsOf(idsOf(one), one.groupBy, board));
    this.#waiting = [...others, mine];
    try {
      const answered = board.dropCards({
        viewId: view.id,
        cardIds,
        ...(changeColumn ? { optionId } : {}),
        // A place among the cards the column shows: the store counts the hidden ones in.
        ...(index === undefined ? {} : { index, shown }),
      });
      // Most are shown by the store at once, before its answer; of one that is, every card is
      // where it goes, also one that was there before.
      const now = spotsOf(cardIds, groupBy, board);
      const waits = now.every((spot, at) => spot === from[at]);
      const put = cards.map((card, at): Carried => ({ ...card, after: now[at] }));
      this.#waiting = [
        ...others.map((one, at) => renumbered(one, was[at] ?? [], board)),
        waits ? mine : { ...mine, cards: put },
      ];
      await answered;
    } finally {
      this.#answer(key, board);
    }
  }
}
