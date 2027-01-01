/**
 * Cards dropped on a view, executed as one atomic `moveViewCards` server
 * transaction and one step of undo: places the moved cards between their new
 * neighbours in the board's manual order, the cards' own (`order`), and (when
 * dropped into another column) gives them the column's value. Moved into the
 * column of done, a card that repeats makes its next card; one that advances its
 * own due date instead is sent as it was read (`readAt`), so that of two drops of
 * the same occurrence the second is refused rather than advancing it twice. The undo sets the
 * moved cards back in one write (`revertCards`): their places, the places of
 * the cards the server numbered anew to make room, their values, the next
 * cards, which go while the cards repeat again, the due dates and bodies of
 * those advanced in place, and the rules of those whose last occurrence ended
 * their series (`card-advances.ts`).
 *
 * Drops go side by side, each a request of its own. A refused one is taken off the
 * board alone (`takeBackDrop`): what other drops, answers and people did to it since stays.
 */
import { placeCardsAt } from '../logic/card-places.ts';
import type { Recurrence } from '../logic/recurrence.ts';
import { manualComparator } from '../logic/sort.ts';
import {
  cardPlace,
  cardProperty,
  withCardPlace,
  type BoardView,
  type Card,
  type PropertyValue,
} from '../logic/wire.ts';

import type { CardMovesInput, CardRevertInput, CardSummary } from './backend.ts';
import { withCardProperty, type CardDrop } from './board-parts.ts';
import { performBoardAction } from './board-sync.ts';
import type { BoardStore } from './board.svelte.ts';
import { droppedCardOrder, placeAmongAll } from './card-order.ts';
import {
  completesAdvancing,
  completionReverted,
  noteAdvances,
  readNow,
  type Advance,
} from './card-advances.ts';
import { revertCardsForUndo, takingBack } from './card-reverts.ts';
import { nextCardNotices, nextMadeBy, type MadeNext } from './next-cards.svelte.ts';

interface PlannedCardDrop {
  viewId: string;
  targetIds: string[];
  groupBy: string | undefined;
  optionId: string | undefined;
  /** The places of the moved cards before the drop (`''` for none). */
  prevPlaces: Map<string, string>;
  prevValues: Map<string, string>;
  needsOrderChange: boolean;
  needsGroupChange: boolean;
  forwardMove: CardMovesInput;
}

function planCardDrop(board: BoardStore, view: BoardView, drop: CardDrop): PlannedCardDrop | null {
  const groupBy = board.groupingOf(view)?.id;
  const optionId = drop.optionId;
  const valueOf = (card: Card): string => {
    const value = groupBy ? card.fields.properties[groupBy] : undefined;
    return typeof value === 'string' ? value : '';
  };

  const shown = [...board.realCards].sort(manualComparator);
  const movedIds = shown.filter((c) => drop.cardIds.includes(c.id)).map((c) => c.id);
  const targetIds = movedIds.length > 0 ? movedIds : [...drop.cardIds];
  const shownIds = shown.map((card) => card.id);

  let afterCardId: string | undefined;
  let nextCardOrder = shownIds;
  if (drop.index !== undefined) {
    const column = shown
      .filter((card) => !targetIds.includes(card.id))
      .filter((card) => optionId === undefined || valueOf(card) === optionId)
      .map((card) => card.id);
    const insertIndex = drop.shown
      ? placeAmongAll(
          column,
          drop.shown.filter((id) => !targetIds.includes(id)),
          drop.index,
        )
      : drop.index;
    nextCardOrder = droppedCardOrder(shownIds, column, targetIds, insertIndex);
    const firstMovedAt = nextCardOrder.indexOf(targetIds[0] ?? '');
    afterCardId = firstMovedAt <= 0 ? '' : (nextCardOrder[firstMovedAt - 1] ?? '');
  }

  const prevPlaces = new Map(
    targetIds.map((id) => {
      const card = board.card(id);
      return [id, (card && cardPlace(card)) ?? ''] as const;
    }),
  );
  const prevValues = new Map<string, string>();
  if (groupBy && optionId !== undefined) {
    for (const id of targetIds) {
      const card = board.card(id);
      if (card) prevValues.set(id, valueOf(card));
    }
  }

  const needsOrderChange =
    afterCardId !== undefined && nextCardOrder.some((id, idx) => shownIds[idx] !== id);
  const needsGroupChange =
    Boolean(groupBy && optionId !== undefined) &&
    targetIds.some((id) => {
      const card = board.card(id);
      return card !== undefined && valueOf(card) !== optionId;
    });
  if (!needsOrderChange && !needsGroupChange) return null;

  const forwardMove: CardMovesInput = {
    cardIds: targetIds,
    ...(afterCardId === undefined ? {} : { afterCardId }),
    ...(needsGroupChange && groupBy !== undefined
      ? { groupPropertyId: groupBy, groupValue: optionId === '' ? null : (optionId ?? null) }
      : {}),
  };

  return {
    viewId: view.id,
    targetIds,
    groupBy,
    optionId,
    prevPlaces,
    prevValues,
    needsOrderChange,
    needsGroupChange,
    forwardMove,
  };
}

/** What a drop changed of a card before its answer, over the version of the card there was. */
interface Change<T> {
  readonly before: T | undefined;
  readonly after: T | undefined;
  readonly updatedAt: number;
}

/** What a drop the board shows before its answer changed, by card. */
interface ShownDrop {
  readonly plan: PlannedCardDrop;
  readonly places: ReadonlyMap<string, Change<string>>;
  /** The values of the property the cards are grouped by. */
  readonly groups: ReadonlyMap<string, Change<PropertyValue>>;
  /** The server did it, and one shown before it has no answer yet. */
  answered?: boolean;
}

/** The drops each board shows, in the order they were shown, from the first with no answer yet. */
const unanswered = new WeakMap<BoardStore, Map<CardDrop, ShownDrop>>();

function unansweredOn(board: BoardStore): Map<CardDrop, ShownDrop> {
  const drops = unanswered.get(board) ?? new Map<CardDrop, ShownDrop>();
  unanswered.set(board, drops);
  return drops;
}

/**
 * `cards` with a drop done as the server will do it: the moved cards' places,
 * right after the card the move names, those of the cards numbered anew for
 * them, and the moved cards' group.
 */
function withDrop(
  cards: readonly CardSummary[],
  plan: PlannedCardDrop,
): { cards: CardSummary[]; shown: ShownDrop } {
  const moved = new Set(plan.targetIds);
  const { afterCardId } = plan.forwardMove;
  const orders = new Map<string, string>();
  if (afterCardId !== undefined) {
    const ordered = cards.filter((card) => !card.fields.isTemplate).sort(manualComparator);
    const others = ordered
      .filter((card) => !moved.has(card.id))
      .map((card) => ({ id: card.id, order: cardPlace(card), createdAt: card.createdAt }));
    const at = others.findIndex((card) => card.id === afterCardId) + 1;
    if (plan.targetIds.some((id, index) => ordered[at + index]?.id !== id)) {
      const placing = placeCardsAt(others, at, plan.targetIds.length);
      for (const [index, id] of plan.targetIds.entries()) {
        orders.set(id, placing.orders[index] ?? '');
      }
      for (const [id, order] of placing.renumbered) orders.set(id, order);
    }
  }
  const groupBy = plan.needsGroupChange ? plan.groupBy : undefined;
  const value = plan.optionId === '' ? undefined : plan.optionId;
  const places = new Map<string, Change<string>>();
  const groups = new Map<string, Change<PropertyValue>>();
  const next = cards.map((card) => {
    const { id, updatedAt } = card;
    const order = orders.get(id);
    if (order !== undefined) {
      places.set(id, { before: cardPlace(card), after: order || undefined, updatedAt });
    }
    const placed = order === undefined ? card : withCardPlace(card, order);
    if (groupBy === undefined || !moved.has(id)) return placed;
    groups.set(id, { before: cardProperty(card, groupBy), after: value, updatedAt });
    return { ...placed, ...withCardProperty(placed, groupBy, value) };
  });
  return { cards: next, shown: { plan, places, groups } };
}

/** Whether a card is as a drop left it: it has the value it gave, and the server sent none since. */
const isAsLeft = <T>(
  change: Change<T> | undefined,
  { updatedAt }: Card,
  value: T | undefined,
): change is Change<T> => change?.updatedAt === updatedAt && change.after === value;

/** `cards` without what a drop changed of those that still are as it left them; the same where none is. */
function withoutDrop(
  cards: readonly CardSummary[],
  { plan: { groupBy }, places, groups }: ShownDrop,
): readonly CardSummary[] {
  const back = cards.map((card) => {
    const place = places.get(card.id);
    const placed = isAsLeft(place, card, cardPlace(card))
      ? withCardPlace(card, place.before ?? '')
      : card;
    const group = groups.get(card.id);
    if (groupBy === undefined || !isAsLeft(group, card, cardProperty(card, groupBy))) return placed;
    const { [groupBy]: _left, ...others } = placed.fields.properties;
    const properties = group.before === undefined ? others : { ...others, [groupBy]: group.before };
    return { ...placed, fields: { ...placed.fields, properties } };
  });
  return back.some((card, at) => card !== cards[at]) ? back : cards;
}

/** Shows a drop before the server answers, the board's cards changed once for all it moves; what it changed. */
function applyOptimisticCardDrop(board: BoardStore, plan: PlannedCardDrop): ShownDrop {
  const { cards, shown } = withDrop(board.cards, plan);
  if (shown.places.size + shown.groups.size > 0) board.cards = cards;
  return shown;
}

/**
 * Whether the board shows `drop`, not answered yet: each card it changed is where it put it, or
 * is gone or was changed again by a drop shown after it. Not while it waits its turn, nor once
 * the server sent one of them as it was without it.
 */
export function showsDrop(board: BoardStore, drop: CardDrop): boolean {
  const drops = unansweredOn(board);
  const shown = drops.get(drop);
  if (!shown) return false;
  const all = [...drops.values()];
  const later = all.slice(all.indexOf(shown) + 1);
  const { groupBy } = shown.plan;
  const isThere = <T>(
    of: 'places' | 'groups',
    [id, change]: [string, Change<T>],
    valueOf: (card: Card) => T | undefined,
  ): boolean => {
    const card = board.cardsById.get(id);
    return !card || later.some((one) => one[of].has(id)) || change.after === valueOf(card);
  };
  return (
    [...shown.places].every((one) => isThere('places', one, cardPlace)) &&
    [...shown.groups].every((one) =>
      isThere('groups', one, (card) => (groupBy ? cardProperty(card, groupBy) : undefined)),
    )
  );
}

/**
 * Takes a refused drop off the board, and it alone. Those shown after it were placed next to
 * where it had its cards: they are done again over what is left, as the server does them. A
 * card the server sent since is not touched, as it says itself where it is.
 */
function takeBackDrop(board: BoardStore, refused: CardDrop): void {
  const drops = unansweredOn(board);
  const all = [...drops];
  const again: [CardDrop, PlannedCardDrop][] = [];
  let cards: readonly CardSummary[] = board.cards;
  for (const [drop, shown] of all.slice([...drops.keys()].indexOf(refused)).reverse()) {
    if (shown.answered) continue;
    const without = withoutDrop(cards, shown);
    if (without !== cards && drop !== refused) again.unshift([drop, shown.plan]);
    cards = without;
  }
  for (const [drop, plan] of again) {
    const done = withDrop(cards, plan);
    drops.set(drop, done.shown);
    cards = done.cards;
  }
  drops.delete(refused);
  if (cards !== board.cards) board.cards = [...cards];
}

/** Forgets the drops that were answered, up to the first that was not: no other asks for them. */
function forgetAnswered(board: BoardStore): void {
  const drops = unansweredOn(board);
  for (const [drop, { answered }] of drops) {
    if (!answered) return;
    drops.delete(drop);
  }
}

/** The moved cards of `plan` it completes, as the board shows them now, that advance their own due date. */
function completedAdvancing(board: BoardStore, plan: PlannedCardDrop): string[] {
  const groupBy = plan.needsGroupChange ? plan.groupBy : undefined;
  if (groupBy === undefined) return [];
  const value = plan.optionId === '' ? undefined : plan.optionId;
  return plan.targetIds.filter((id) => {
    const card = board.card(id);
    return card && completesAdvancing(board.board, card, withCardProperty(card, groupBy, value));
  });
}

/** What the last redo of a drop did that its undo gives back, by moved card. */
interface DropDid {
  /** The cards numbered anew, with their places before it. */
  companions: Map<string, string>;
  /** The next cards it made. */
  made: Map<string, MadeNext>;
  /** What it advanced of the cards it advanced in place. */
  advanced: Map<string, Advance>;
  /** The rules it took away from the cards whose last occurrence it completed. */
  ended: Map<string, Recurrence>;
}

/**
 * Takes back a drop in one write: the places of the moved cards and of those
 * numbered anew for them (`companions`, by their place before), the values,
 * and what the completions it made did (by moved card).
 */
async function undoCardDrop(board: BoardStore, plan: PlannedCardDrop, did: DropDid): Promise<void> {
  const groupBy = plan.needsGroupChange ? plan.groupBy : undefined;
  const items: CardRevertInput[] = plan.targetIds.map((cardId) => {
    const prev = plan.prevValues.get(cardId);
    const values: Pick<CardRevertInput, 'updatedProperties' | 'deletedProperties'> =
      groupBy === undefined || prev === undefined
        ? {}
        : prev === ''
          ? { deletedProperties: [groupBy] }
          : { updatedProperties: { [groupBy]: prev } };
    return {
      ...completionReverted(cardId, values, did.advanced.get(cardId), did.ended.get(cardId)),
      ...(plan.needsOrderChange ? { order: plan.prevPlaces.get(cardId) ?? '' } : {}),
      ...takingBack(did.made.get(cardId)),
    };
  });
  const { companions } = did;
  for (const [cardId, order] of companions) {
    if (!plan.targetIds.includes(cardId)) items.push({ cardId, order });
  }
  await revertCardsForUndo(board, items);
}

/** Drops cards; whether the server did it. Not where nothing moves, nor where it refused, which is told. */
export async function dropCardsOn(board: BoardStore, drop: CardDrop): Promise<boolean> {
  const view = board.view(drop.viewId);
  if (!view || drop.cardIds.length === 0) return false;
  const plan = planCardDrop(board, view, drop);
  if (!plan) return false;

  let said = false;
  const did: DropDid = {
    companions: new Map(),
    made: new Map(),
    advanced: new Map(),
    ended: new Map(),
  };
  const { made, companions } = did;
  const changed = plan.needsGroupChange && plan.groupBy ? [plan.groupBy] : [];
  const performing = performBoardAction(
    board,
    async () => {
      // Those it completes that advance their own due date are sent as read once no
      // write of one of them alone is under way; any other drop is shown at once.
      const completing = completedAdvancing(board, plan);
      const move =
        completing.length === 0
          ? plan.forwardMove
          : { ...plan.forwardMove, readAt: await readNow(board, completing) };
      const prevCards = board.cards;
      const drops = unansweredOn(board);
      // Last of them, also where it is done again after an undo.
      drops.delete(drop);
      drops.set(drop, applyOptimisticCardDrop(board, plan));
      try {
        const res = await board.workspace.backend.moveViewCards(
          board.boardId,
          plan.viewId,
          move,
          said ? { quiet: true } : undefined,
        );
        said = true;
        made.clear();
        companions.clear();
        const byId = new Map(prevCards.map((card) => [card.id, card]));
        const answered = new Map(res.cards.map((card) => [card.id, card]));
        for (const updated of res.cards) {
          const next = nextMadeBy(byId.get(updated.id), updated);
          if (next) made.set(updated.id, next);
        }
        const moved = new Map(res.cards.map((card) => [card.id, byId.get(card.id)]));
        noteAdvances(
          board.board,
          moved,
          (id) => answered.get(id),
          changed,
          did.advanced,
          did.ended,
        );
        for (const renumbered of res.companionCards) {
          const was = byId.get(renumbered.id);
          companions.set(renumbered.id, (was && cardPlace(was)) ?? '');
        }
        // What it changed by now: a refused one before it may have had it done again.
        const shown = drops.get(drop);
        if (shown) shown.answered = true;
        board.receiveCards([...res.cards, ...res.companionCards]);
        return true;
      } catch (error) {
        takeBackDrop(board, drop);
        throw error;
      } finally {
        forgetAnswered(board);
      }
    },
    () => undoCardDrop(board, plan, did),
    'moveCard',
  );
  const step = board.workspace.undo.currentStep;
  const accepted = await performing;
  if (made.size > 0) nextCardNotices(board.workspace).say([...made.values()], step);
  return accepted === true;
}
