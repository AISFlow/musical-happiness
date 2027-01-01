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
 * board alone (`card-drop-shown.ts`).
 */
import type { Recurrence } from '../logic/recurrence.ts';
import { manualComparator } from '../logic/sort.ts';
import { cardPlace, type BoardView, type Card } from '../logic/wire.ts';

import type { CardMovesInput, CardRevertInput } from './backend.ts';
import { withCardProperty, type CardDrop } from './board-parts.ts';
import { performBoardAction } from './board-sync.ts';
import type { BoardStore } from './board.svelte.ts';
import {
  answerDrop,
  forgetAnswered,
  showDrop,
  takeBackDrop,
  type PlannedCardDrop,
} from './card-drop-shown.ts';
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
  const prevUpdatedAt = new Map<string, number>();
  for (const id of targetIds) {
    const card = board.card(id);
    if (card) prevUpdatedAt.set(id, card.updatedAt);
  }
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
    prevUpdatedAt,
    needsOrderChange,
    needsGroupChange,
    forwardMove,
  };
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
      showDrop(board, drop, plan);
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
        const all = [...res.cards, ...res.companionCards];
        answerDrop(board, drop, all);
        board.receiveCards(all);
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
