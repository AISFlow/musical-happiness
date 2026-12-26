/**
 * What the tests of Auto-shift stand on: a board in memory whose writes are undone
 * as the app's are, cards with dates, and the chart's date changes over them.
 */
import type { CalendarDate } from '$lib/logic/dates.ts';
import { axisOf } from '$lib/logic/gantt.ts';
import { UndoManager } from '$lib/logic/undo.ts';
import {
  cardProperty,
  createCard,
  type relationLink,
  setCardProperty,
  type Card,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { mountDateChange, type ReactiveGate } from './date-change-host.svelte.ts';

export const DUE: PropertyTemplate = { id: 'due', name: 'Due', type: 'date', options: [] };
export const AFTER: PropertyTemplate = {
  id: 'after',
  name: 'After',
  type: 'relation',
  options: [],
};

const mountedChanges: (() => void)[] = [];

/** Lets go of every chart a test made. */
export function destroyDateChanges(): void {
  while (mountedChanges.length > 0) mountedChanges.pop()?.();
}

export interface UndoBoardOptions {
  timeZone?: string;
  canEdit?: boolean;
  gate?: ReactiveGate;
  shouldFail?: (cardId: string, value: PropertyValue | undefined) => boolean;
  beforeWrite?: (cardId: string, value: PropertyValue | undefined) => Promise<void> | undefined;
}

/** A board of `cards` whose writes can be undone, held back (`beforeWrite`) or refused (`shouldFail`). */
export function buildUndoBoard(cards: Card[], options: UndoBoardOptions = {}) {
  const timeZone = options.timeZone ?? 'Asia/Seoul';
  const undo = new UndoManager();
  const writes: { cardId: string; propertyId: string; value: PropertyValue | undefined }[] = [];
  const store = {
    cards,
    get canEdit(): boolean {
      return options.gate ? options.gate.canEdit : (options.canEdit ?? true);
    },
    get realCards() {
      return store.cards;
    },
    workspace: {
      regional: { timeZone, weekStart: 7 as const },
      locale: 'en',
      undo,
    },
    card(id: string | undefined) {
      return store.cards.find((c) => c.id === id);
    },
    inOneStep<T>(gesture: (groupId: string) => Promise<T>): Promise<T> {
      return undo.group(gesture);
    },
    async setCardProperty(
      cardId: string,
      propertyId: string,
      value: PropertyValue | undefined,
      groupId?: string,
    ): Promise<void> {
      writes.push({ cardId, propertyId, value });
      const current = store.card(cardId);
      if (!current) return;
      const previous = cardProperty(current, propertyId);
      try {
        await undo.perform(
          async () => {
            await options.beforeWrite?.(cardId, value);
            if (options.shouldFail?.(cardId, value)) throw new Error(`refused ${cardId}`);
            store.cards = store.cards.map((c) =>
              c.id === cardId
                ? {
                    ...c,
                    fields: {
                      ...c.fields,
                      properties:
                        value === undefined
                          ? Object.fromEntries(
                              Object.entries(c.fields.properties).filter(([k]) => k !== propertyId),
                            )
                          : { ...c.fields.properties, [propertyId]: value },
                    },
                  }
                : c,
            );
          },
          async () => {
            store.cards = store.cards.map((c) =>
              c.id === cardId
                ? {
                    ...c,
                    fields: {
                      ...c.fields,
                      properties:
                        previous === undefined
                          ? Object.fromEntries(
                              Object.entries(c.fields.properties).filter(([k]) => k !== propertyId),
                            )
                          : { ...c.fields.properties, [propertyId]: previous },
                    },
                  }
                : c,
            );
          },
          'changeProperty',
          groupId,
        );
      } catch {
        // Matches `performBoardAction`: backend refusals are reported and swallowed after rollback.
      }
    },
  };
  return {
    board: store as unknown as BoardStore,
    undo,
    store,
    writes,
    dueOf: (id: string): PropertyValue | undefined => {
      const found = store.card(id);
      return found ? cardProperty(found, DUE.id) : undefined;
    },
  };
}

/** A card with a due date, and what it comes after. */
export function datedCard(
  id: string,
  due: PropertyValue,
  links: ReturnType<typeof relationLink>[] = [],
): Card {
  const c = createCard();
  c.id = id;
  setCardProperty(c, DUE.id, due);
  if (links.length > 0) setCardProperty(c, AFTER.id, links);
  return c;
}

/** The date changes of a chart of `board`, until `destroyDateChanges`. */
export function createDateChange(
  board: BoardStore,
  template: () => PropertyTemplate | undefined = () => DUE,
  dependency: () => PropertyTemplate | undefined = () => AFTER,
) {
  const axis = axisOf({
    zoom: 'week',
    weekStart: 7,
    today: '2026-11-10' as CalendarDate,
    spans: [],
  });
  const mounted = mountDateChange({
    board: () => board,
    template,
    dependency,
    scroller: () => undefined,
    axis: () => axis,
    rem: () => 16,
    daysRoom: () => 800,
    showDay: () => undefined,
    closeUndated: () => undefined,
    undatedButton: () => null,
  });
  mountedChanges.push(mounted.destroy);
  return mounted.dateChange;
}
