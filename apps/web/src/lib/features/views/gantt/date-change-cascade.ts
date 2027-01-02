/**
 * The dates an Auto-shift writes after a card's own (`date-change.svelte.ts`): which cards
 * follow it, and to when; each written, or taken back, as a step of the board's undo.
 */
import { cardDays, datesWritable, movedValue } from '$lib/logic/calendar.ts';
import type { DateValue } from '$lib/logic/dates.ts';
import { cascadeAutoShift, relationEdges, type Days } from '$lib/logic/dependencies.ts';
import type { Step } from '$lib/logic/undo-parts.ts';
import {
  cardProperty,
  formatDateValue,
  parseDateValue,
  type Card,
  type PropertyTemplate,
  type PropertyValue,
  type StoredDateValue,
} from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

export function encodeCardDate(
  card: Card,
  propertyId: string,
  change: (value: DateValue) => DateValue,
): StoredDateValue | undefined {
  const next = formatDateValue(change(parseDateValue(cardProperty(card, propertyId))));
  if (!next) return undefined;
  const readBack = formatDateValue(parseDateValue(next));
  return readBack?.from === next.from && readBack.to === next.to ? next : undefined;
}

export function keptCardDate(
  board: BoardStore,
  cardId: string,
  propertyId: string,
  expected: StoredDateValue,
): boolean {
  const now = board.card(cardId);
  if (!now) return false;
  const kept = formatDateValue(parseDateValue(cardProperty(now, propertyId)));
  return kept?.from === expected.from && kept.to === expected.to;
}

/** Computes successor property writes in topological order for an Auto-shift date change. */
export function planAutoShiftWrites(
  cards: readonly Card[],
  template: PropertyTemplate,
  dependencyPropertyId: string | undefined,
  rootCard: Card,
  nextRootValue: PropertyValue,
  timeZone: string,
): { writes: { cardId: string; value: StoredDateValue }[]; cycleDetected: boolean } {
  if (!dependencyPropertyId || !datesWritable(template)) {
    return { writes: [], cycleDetected: false };
  }
  const previousRootDays = cardDays(rootCard, template, timeZone);
  const updatedRoot: Card = {
    ...rootCard,
    fields: {
      ...rootCard.fields,
      properties: { ...rootCard.fields.properties, [template.id]: nextRootValue },
    },
  };
  const nextRootDays = cardDays(updatedRoot, template, timeZone);
  if (!previousRootDays || !nextRootDays) return { writes: [], cycleDetected: false };

  const byId = Object.create(null) as Record<string, Card | undefined>;
  const spans = Object.create(null) as Record<string, Days | undefined>;
  const encoded = Object.create(null) as Record<string, StoredDateValue | undefined>;
  for (const card of cards) {
    byId[card.id] = card;
    const span = cardDays(card, template, timeZone);
    if (span) spans[card.id] = span;
  }
  const edges = relationEdges(cards, dependencyPropertyId);
  const { moves, cycleDetected } = cascadeAutoShift(
    edges,
    (id) => spans[id],
    rootCard.id,
    nextRootDays,
    previousRootDays,
    (id, nextDays) => {
      const card = byId[id];
      if (!card) return false;
      const value = encodeCardDate(card, template.id, (current) =>
        movedValue(current, nextDays.first, timeZone),
      );
      if (!value) return false;
      encoded[id] = value;
      return true;
    },
  );
  const writes = moves.flatMap((move) => {
    const value = encoded[move.cardId];
    return value ? [{ cardId: move.cardId, value }] : [];
  });
  return { writes, cycleDetected };
}

export interface WrittenCardSnapshot {
  cardId: string;
  prior: PropertyValue | undefined;
  expected: StoredDateValue;
  step: Step;
}

export type CascadeWriteOutcome =
  { kind: 'noop' } | { kind: 'failed' } | { kind: 'committed'; snapshot: WrittenCardSnapshot };

export async function writeCascadeCard(
  board: BoardStore,
  groupId: string,
  cardId: string,
  propertyId: string,
  target: StoredDateValue,
): Promise<CascadeWriteOutcome> {
  const before = board.card(cardId);
  if (!before) return { kind: 'failed' };
  if (keptCardDate(board, cardId, propertyId, target)) return { kind: 'noop' };
  const prior = cardProperty(before, propertyId);
  const undo = board.workspace.undo;
  const prevStep = undo.latestGroupStep(groupId);
  const writing = board.setCardProperty(cardId, propertyId, target, groupId);
  const placed = undo.latestGroupStep(groupId);
  const step = placed !== prevStep ? placed : undefined;
  await writing;
  if (!board.card(cardId) || !step || !undo.hasGroupStep(groupId, step)) return { kind: 'failed' };
  return { kind: 'committed', snapshot: { cardId, prior, expected: target, step } };
}

export async function revertCascadeCard(
  board: BoardStore,
  rollbackGroupId: string,
  snap: WrittenCardSnapshot,
  propertyId: string,
): Promise<boolean> {
  const undo = board.workspace.undo;
  const prevStep = undo.latestGroupStep(rollbackGroupId);
  const writing = board.setCardProperty(snap.cardId, propertyId, snap.prior, rollbackGroupId);
  const placed = undo.latestGroupStep(rollbackGroupId);
  const step = placed !== prevStep ? placed : undefined;
  await writing;
  return step !== undefined && undo.hasGroupStep(rollbackGroupId, step);
}
