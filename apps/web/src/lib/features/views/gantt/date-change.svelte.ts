/**
 * State, focus restoration, and cascading Auto-shift date writes for Gantt
 * bar drags and the "Change date" day picker.
 */
import { tick } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';
import {
  cardDays,
  datesWritable,
  movedValue,
  resizedValue,
  type BarGrip,
} from '$lib/logic/calendar.ts';
import type { CalendarDate, DateValue } from '$lib/logic/dates.ts';
import { cascadeAutoShift, relationEdges, type Days } from '$lib/logic/dependencies.ts';
import { xOfDay, type Axis } from '$lib/logic/gantt.ts';
import {
  cardProperty,
  formatDateValue,
  parseDateValue,
  type Card,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/index.ts';

export interface GanttDateChangeSource {
  board: () => BoardStore;
  template: () => PropertyTemplate | undefined;
  dependency: () => PropertyTemplate | undefined;
  scroller: () => HTMLElement | undefined;
  axis: () => Axis;
  rem: () => number;
  daysRoom: () => number;
  showDay: (date: CalendarDate) => void;
  closeUndated: () => void;
  undatedButton: () => HTMLElement | null | undefined;
}

function encodeCardDate(
  card: Card,
  propertyId: string,
  change: (value: DateValue) => DateValue,
): { from: string | number; to?: string | number } | undefined {
  const next = formatDateValue(change(parseDateValue(cardProperty(card, propertyId))));
  if (!next) return undefined;
  const readBack = formatDateValue(parseDateValue(next));
  return readBack?.from === next.from && readBack.to === next.to ? next : undefined;
}

function keptCardDate(
  board: BoardStore,
  cardId: string,
  propertyId: string,
  expected: { from: string | number; to?: string | number },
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
): { writes: { cardId: string; value: PropertyValue }[]; cycleDetected: boolean } {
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
  );
  const writes = moves.flatMap((move) => {
    const card = byId[move.cardId];
    if (!card) return [];
    const value = encodeCardDate(card, template.id, (current) =>
      movedValue(current, move.to.first, timeZone),
    );
    return value ? [{ cardId: card.id, value }] : [];
  });
  return { writes, cycleDetected };
}

export class GanttDateChange {
  readonly #source: GanttDateChangeSource;

  cardId = $state<string | undefined>(undefined);
  open = $state(false);
  row = $state<HTMLElement | null>(null);
  autoShift = $state(false);
  writing = $state(0);
  status = $state('');
  /** The card last named to the picker: the picker forgets it as it closes. Not reactive. */
  #changed: string | undefined;

  constructor(source: GanttDateChangeSource) {
    this.#source = source;
  }

  readonly setAutoShift = (next: boolean): void => {
    this.autoShift = next;
  };

  /** Wraps `BoardStore` so "Change date" in `DayPicker` also honors Auto-shift in one undo step. */
  readonly pickerBoard = $derived.by<BoardStore>(() => {
    const board = this.#source.board();
    return new Proxy(board, {
      get: (target, prop) => {
        if (prop === 'setCardProperty') {
          return async (
            cardId: string,
            propertyId: string,
            value: PropertyValue | undefined,
            groupId?: string,
          ): Promise<void> => {
            const template = this.#source.template();
            const card = target.card(cardId);
            const parsed = formatDateValue(parseDateValue(value));
            if (
              groupId === undefined &&
              this.autoShift &&
              parsed !== undefined &&
              card &&
              template?.id === propertyId &&
              datesWritable(template)
            ) {
              await this.#applyDateChange(target, card, template, parsed);
              return;
            }
            await target.setCardProperty(cardId, propertyId, value, groupId);
          };
        }
        const member: unknown = Reflect.get(target, prop, target);
        return typeof member === 'function'
          ? (...args: unknown[]): unknown =>
              (member as (...callArgs: unknown[]) => unknown).apply(target, args)
          : member;
      },
    });
  });

  /** Writes a dragged bar's new days, cascading to violated successors when Auto-shift is enabled. */
  readonly drop = (cardId: string, grip: BarGrip, days: Days): void => {
    const board = this.#source.board();
    const card = board.card(cardId);
    const template = this.#source.template();
    if (!card || !template || !datesWritable(template)) return;
    const timeZone = board.workspace.regional.timeZone;
    const nextValue = encodeCardDate(card, template.id, (value) =>
      grip === 'move'
        ? movedValue(value, days.first, timeZone)
        : resizedValue(value, grip, grip === 'start' ? days.first : days.last, timeZone),
    );
    if (!nextValue) return;
    this.writing += 1;
    void this.#applyDateChange(board, card, template, nextValue).finally(() => {
      this.writing -= 1;
    });
  };

  async #applyDateChange(
    board: BoardStore,
    rootCard: Card,
    template: PropertyTemplate,
    nextRootValue: { from: string | number; to?: string | number },
  ): Promise<void> {
    this.status = '';
    const dependency = this.#source.dependency();
    if (!this.autoShift || !dependency) {
      await board.setCardProperty(rootCard.id, template.id, nextRootValue);
      return;
    }
    const timeZone = board.workspace.regional.timeZone;
    const { writes, cycleDetected } = planAutoShiftWrites(
      board.realCards,
      template,
      dependency.id,
      rootCard,
      nextRootValue,
      timeZone,
    );
    if (writes.length === 0) {
      await board.setCardProperty(rootCard.id, template.id, nextRootValue);
    } else {
      await board.inOneStep(async (groupId) => {
        await Promise.all([
          board.setCardProperty(rootCard.id, template.id, nextRootValue, groupId),
          ...writes.map(({ cardId, value }) =>
            board.setCardProperty(cardId, template.id, value, groupId),
          ),
        ]);
      });
    }
    if (!keptCardDate(board, rootCard.id, template.id, nextRootValue)) return;
    const messages = [
      writes.length > 0 ? m.gantt_autoshift_shifted({ count: writes.length }) : undefined,
      cycleDetected ? m.gantt_autoshift_cycle_stopped() : undefined,
    ].filter((part) => part !== undefined);
    if (messages.length > 0) this.status = messages.join(' ');
  }

  /** "Change date" in a card's "…": the picker opens by the card's row. */
  readonly change = async (cardId: string): Promise<void> => {
    this.row =
      this.#source.scroller()?.querySelector<HTMLElement>(`[data-row="${CSS.escape(cardId)}"]`) ??
      null;
    this.#source.closeUndated();
    this.cardId = cardId;
    this.#changed = cardId;
    await tick();
    this.open = true;
  };

  /** The picker has closed: the focus goes back to the card's bar, or to "No date". */
  readonly closed = async (): Promise<void> => {
    await tick();
    const cardId = this.#changed;
    const row = cardId
      ? this.#source.scroller()?.querySelector<HTMLElement>(`[data-row="${CSS.escape(cardId)}"]`)
      : null;
    this.row = null;
    const back = row?.querySelector<HTMLElement>('[data-bar]');
    if (back) back.focus();
    else this.#source.undatedButton()?.focus();
  };

  /** The board kept a move to `date`: the day comes into sight, if it is not. */
  readonly moved = (date: CalendarDate): void => {
    const scroller = this.#source.scroller();
    if (!scroller) return;
    const axis = this.#source.axis();
    const x = (xOfDay(axis, date) + axis.dayWidth / 2) * this.#source.rem() - scroller.scrollLeft;
    if (x < 0 || x > this.#source.daysRoom()) this.#source.showDay(date);
  };
}
