/**
 * Completions of cards that advance their own due date (`advance_due`): the server sets the
 * same card due on its next date and not done again. Such a completion is sent as the card
 * was read (`readAt`), so that two of one occurrence advance it once; its undo gives the due
 * date before back with the value it had before (the server keeps the chain for a date of it),
 * and its redo completes the card as the undo left it.
 */
import { duePropertyOf, isDoneValue } from '../logic/recurrence.ts';
import {
  cardProperty,
  cardRecurrence,
  type Card,
  type Container,
  type PropertyValue,
} from '../logic/wire.ts';

import type { CardPatch } from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import { sameValue } from './inverse-values.ts';

/** Whether `after`, the change of `before`, completes a card that advances its own due date. */
export function completesAdvancing(
  board: Container | undefined,
  before: Card,
  after: Card,
): boolean {
  const rule = board?.doneWhen;
  if (!rule || cardRecurrence(before)?.mode !== 'advance_due') return false;
  return (
    !isDoneValue(rule, cardProperty(before, rule.propertyId)) &&
    isDoneValue(rule, cardProperty(after, rule.propertyId))
  );
}

/**
 * The `updatedAt` the cards of `cardIds` have once no write of one of them alone is under
 * way, by card: the `readAt` of a write of several cards that completes them.
 */
export async function readNow(
  store: Pick<BoardStore, 'settled' | 'card'>,
  cardIds: readonly string[],
): Promise<Record<string, number>> {
  await store.settled(cardIds);
  const read: Record<string, number> = {};
  for (const cardId of cardIds) {
    const card = store.card(cardId);
    if (card) read[cardId] = card.updatedAt;
  }
  return read;
}

/**
 * Whether the value `value` of `propertyId` completes an occurrence of `card`, which
 * advances its own due date: a done value of the property of the board's rule of done.
 */
export function completesAnOccurrence(
  board: Container | undefined,
  card: Card,
  propertyId: string,
  value: PropertyValue | undefined,
): boolean {
  const rule = board?.doneWhen;
  return (
    rule?.propertyId === propertyId &&
    cardRecurrence(card)?.mode === 'advance_due' &&
    isDoneValue(rule, value)
  );
}

/** The properties `patch` sets or clears. */
export function propertiesOf(patch: CardPatch): string[] {
  return [...Object.keys(patch.updatedProperties ?? {}), ...(patch.deletedProperties ?? [])];
}

/**
 * The due value `before` had, by its property, where a change of the properties `changed`,
 * the property of the board's rule of done among them, advanced the card in place: `after` is
 * due otherwise, though the change did not name its due date. What the undo of the completion
 * gives back; undefined where the card was not advanced.
 */
export function advancedFrom(
  board: Container | undefined,
  before: Card,
  after: Card | undefined,
  changed: readonly string[],
): Record<string, PropertyValue> | undefined {
  const due = board && duePropertyOf(board);
  const rule = board?.doneWhen;
  if (!due || !rule || !after || cardRecurrence(before)?.mode !== 'advance_due') return undefined;
  if (!changed.includes(rule.propertyId) || changed.includes(due.id)) return undefined;
  const was = cardProperty(before, due.id);
  if (was === undefined || sameValue(was, cardProperty(after, due.id))) return undefined;
  return { [due.id]: structuredClone(was) };
}

/** The undo of a completion that advanced the card: its values before (`backward`) and its due date before. */
export function undoOfAdvance(
  backward: CardPatch,
  due: Readonly<Record<string, PropertyValue>>,
): CardPatch {
  return { ...backward, updatedProperties: { ...backward.updatedProperties, ...due } };
}

/** Notes in `advanced` the due dates the cards of `before`, as the board shows them now (`now`), were advanced from by a change of `changed`. */
export function noteAdvances(
  board: Container | undefined,
  before: ReadonlyMap<string, Card | undefined>,
  now: (cardId: string) => Card | undefined,
  changed: readonly string[],
  advanced: Map<string, Record<string, PropertyValue>>,
): void {
  advanced.clear();
  for (const [cardId, card] of before) {
    const due = card && advancedFrom(board, card, now(cardId), changed);
    if (due) advanced.set(cardId, due);
  }
}
