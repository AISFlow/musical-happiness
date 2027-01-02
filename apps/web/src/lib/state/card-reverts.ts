/**
 * Cards set back in the undo of a change of several of them, in one request
 * a batch of {@link CARD_BATCH_LIMIT} (`Backend.revertCards`): values, places
 * and the next cards completions made, all or none for each batch. A change
 * of more cards than a batch is set back a batch after another.
 */
import { CARD_BATCH_LIMIT, type CardRevertInput, type CardSummary } from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import { nextCardNotices, type MadeNext } from './next-cards.svelte.ts';

/**
 * Sets the cards of `items` back, and takes the next cards it took back off the
 * board; says so where the task items of some stay unchecked (`restoreTasks`
 * refused: their body was written since the completion). `answered` is given the cards of each
 * batch as the server answered them, also those the board took no longer, showing a newer
 * version by then: a batch refused later takes back none of those before it.
 */
export async function revertCardsForUndo(
  store: BoardStore,
  items: readonly CardRevertInput[],
  answered?: (cards: readonly CardSummary[]) => void,
): Promise<void> {
  const { backend } = store.workspace;
  let tasksKept = 0;
  for (let at = 0; at < items.length; at += CARD_BATCH_LIMIT) {
    const batch = items.slice(at, at + CARD_BATCH_LIMIT);
    for (const item of batch) {
      if (item.takeBackNext) store.deleting(item.takeBackNext.nextId);
    }
    // Each card's values set back are a write of it begun now: the reader's later word
    // over what a card kept unsaved, once stored.
    const writes = batch.map((item) => {
      const patch = {
        ...(item.updatedProperties ? { updatedProperties: item.updatedProperties } : {}),
        ...(item.deletedProperties ? { deletedProperties: [...item.deletedProperties] } : {}),
      };
      return { cardId: item.cardId, patch, order: store.beginCardWrite(item.cardId, patch) };
    });
    let reverted: Awaited<ReturnType<typeof backend.revertCards>>;
    try {
      reverted = await backend.revertCards(store.boardId, batch, { quiet: true });
    } catch (error) {
      for (const write of writes)
        store.cardRefused(write.cardId, write.patch, write.order, undefined, true);
      throw error;
    }
    for (const write of writes) store.cardStored(write.cardId, write.patch, write.order);
    store.receiveCards(reverted.cards);
    answered?.(reverted.cards);
    const gone = new Set(reverted.deletedNextIds);
    if (gone.size > 0) store.cards = store.cards.filter((card) => !gone.has(card.id));
    tasksKept += reverted.tasksNotRestored.length;
  }
  if (tasksKept > 0) nextCardNotices(store.workspace).sayTasksKept(tasksKept);
}

/** What the undo of a completion that made `made` sends to take its next card back. */
export function takingBack(made: MadeNext | undefined): Pick<CardRevertInput, 'takeBackNext'> {
  return made ? { takeBackNext: { nextId: made.nextId, recurrence: made.recurrence } } : {};
}
