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
  type StoredDateValue,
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
): StoredDateValue | undefined {
  const next = formatDateValue(change(parseDateValue(cardProperty(card, propertyId))));
  if (!next) return undefined;
  const readBack = formatDateValue(parseDateValue(next));
  return readBack?.from === next.from && readBack.to === next.to ? next : undefined;
}

function keptCardDate(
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
    $effect(() => {
      if (!this.open && this.cardId === undefined) return;
      const board = source.board();
      const template = source.template();
      if (board.canEdit && datesWritable(template)) return;
      this.#closePicker();
    });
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
            if (!target.canEdit || !template || !datesWritable(template)) return;
            if (template.id !== propertyId) return;
            const card = target.card(cardId);
            const parsed = formatDateValue(parseDateValue(value));
            if (groupId === undefined && this.autoShift && parsed !== undefined && card) {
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
  readonly drop = (
    cardId: string,
    grip: BarGrip,
    days: Days,
    expectedTemplateId?: string,
  ): void => {
    const board = this.#source.board();
    const template = this.#source.template();
    if (!board.canEdit || !template || !datesWritable(template)) return;
    if (expectedTemplateId !== undefined && template.id !== expectedTemplateId) return;
    const card = board.card(cardId);
    if (!card) return;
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
    nextRootValue: StoredDateValue,
  ): Promise<void> {
    if (!board.canEdit || !datesWritable(template)) return;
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
      if (!keptCardDate(board, rootCard.id, template.id, nextRootValue)) return;
      if (cycleDetected) this.status = m.gantt_autoshift_cycle_stopped();
      return;
    }
    const priorValues = Object.create(null) as Record<string, PropertyValue | undefined>;
    priorValues[rootCard.id] = cardProperty(rootCard, template.id);
    for (const { cardId } of writes) {
      const existing = board.card(cardId);
      if (existing) priorValues[cardId] = cardProperty(existing, template.id);
    }
    const { keptWrites, rolledBack } = await board.inOneStep(async (groupId) => {
      await board.setCardProperty(rootCard.id, template.id, nextRootValue, groupId);
      if (!keptCardDate(board, rootCard.id, template.id, nextRootValue)) {
        return { keptWrites: 0, rolledBack: false };
      }
      await Promise.all(
        writes.map(({ cardId, value }) =>
          board.setCardProperty(cardId, template.id, value, groupId),
        ),
      );
      const rootKept = keptCardDate(board, rootCard.id, template.id, nextRootValue);
      const succeeded = writes.filter(({ cardId, value }) =>
        keptCardDate(board, cardId, template.id, value),
      );
      if (!rootKept || succeeded.length < writes.length) {
        const revert: [string, PropertyValue | undefined][] = [
          ...(rootKept
            ? [[rootCard.id, priorValues[rootCard.id]] as [string, PropertyValue | undefined]]
            : []),
          ...succeeded.map(({ cardId }): [string, PropertyValue | undefined] => [
            cardId,
            priorValues[cardId],
          ]),
        ];
        await Promise.all(
          revert.map(([cardId, previous]) =>
            board.setCardProperty(cardId, template.id, previous, groupId),
          ),
        );
        return { keptWrites: 0, rolledBack: true };
      }
      return { keptWrites: succeeded.length, rolledBack: false };
    });
    if (rolledBack || !keptCardDate(board, rootCard.id, template.id, nextRootValue)) return;
    const shifted =
      keptWrites === 1
        ? m.gantt_autoshift_shifted_one()
        : keptWrites > 1
          ? m.gantt_autoshift_shifted_other({ count: keptWrites })
          : undefined;
    const messages = [
      shifted,
      cycleDetected ? m.gantt_autoshift_cycle_stopped() : undefined,
    ].filter((part) => part !== undefined);
    if (messages.length > 0) this.status = messages.join(' ');
  }

  #closePicker(): void {
    const wasActive = this.open || this.cardId !== undefined;
    this.open = false;
    this.cardId = undefined;
    this.row = null;
    if (!wasActive) return;
    void tick().then(() => {
      if (this.open || this.cardId !== undefined) return;
      const active = document.activeElement;
      if (active === null || active === document.body) {
        void this.closed();
      }
    });
  }

  /** "Change date" in a card's "…": the picker opens by the card's row. */
  readonly change = async (cardId: string): Promise<void> => {
    const board = this.#source.board();
    const template = this.#source.template();
    if (!board.canEdit || !datesWritable(template)) return;
    this.row =
      this.#source.scroller()?.querySelector<HTMLElement>(`[data-row="${CSS.escape(cardId)}"]`) ??
      null;
    this.#source.closeUndated();
    this.cardId = cardId;
    this.#changed = cardId;
    await tick();
    if (
      this.cardId !== cardId ||
      !this.#source.board().canEdit ||
      !datesWritable(this.#source.template())
    ) {
      this.#closePicker();
      return;
    }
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
