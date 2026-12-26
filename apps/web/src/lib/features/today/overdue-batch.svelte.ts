/**
 * Overdue cards of today's list chosen together and moved to another day, each
 * by its own change: one that is refused stays chosen, and the next press
 * tries it again and nothing else.
 */
import { SvelteSet } from 'svelte/reactivity';

import { dueDateOf } from '$lib/logic/board-insights-completion.ts';
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { dueOn, rescheduleDay, type ReschedulePreset } from '$lib/logic/today-reschedule.ts';
import { cardProperty, formatDateValue, parseDateValue } from '$lib/logic/wire.ts';
import type { TodayCardItem } from '$lib/state/backend.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { TodayHubStore } from '$lib/state/today-hub.svelte.ts';

import { inTurns } from './in-turns.ts';

/** How many cards are moved at once. */
const AT_ONCE = 3;

export interface BatchRun {
  readonly day: CalendarDate;
  readonly total: number;
  readonly moved: number;
  readonly failed: number;
  readonly over: boolean;
}

export class OverdueBatch {
  readonly #store: TodayHubStore;
  readonly #chosen = new SvelteSet<string>();
  /** The batch under way, or the last one. */
  run = $state.raw<BatchRun | undefined>(undefined);

  /** The overdue cards, those that cannot be moved with them. */
  readonly overdue = $derived.by(() =>
    (this.#store.data?.cards ?? []).filter((card) => card.overdueDays > 0),
  );
  readonly movable = $derived.by(() => this.overdue.filter((card) => this.canMove(card)));
  readonly chosen = $derived.by(() => this.movable.filter((card) => this.#chosen.has(card.cardId)));

  constructor(store: TodayHubStore) {
    this.#store = store;
  }

  get busy(): boolean {
    return this.run !== undefined && !this.run.over;
  }

  /** Whether the reader may change when `card` is due: its board was read, and takes their changes. */
  canMove(card: TodayCardItem): boolean {
    const read = this.#store.board(card.boardId);
    return (
      read !== undefined &&
      read.canEdit &&
      dueDateOf(read.board.cardProperties, read.board.dueDatePropertyId) !== undefined
    );
  }

  isChosen(card: TodayCardItem): boolean {
    return this.#chosen.has(card.cardId);
  }

  choose(card: TodayCardItem, chosen: boolean): void {
    if (chosen) this.#chosen.add(card.cardId);
    else this.#chosen.delete(card.cardId);
  }

  chooseAll(): void {
    for (const card of this.movable) this.#chosen.add(card.cardId);
  }

  clear(): void {
    this.#chosen.clear();
  }

  /** The day a preset is, for the reader now. */
  dayOf(preset: ReschedulePreset, now: number): CalendarDate {
    const { timeZone } = this.#store.workspace.regional;
    return rescheduleDay(preset, dateOfInstant(now, timeZone));
  }

  /** Moves the chosen cards so that they are due on `day`. */
  async moveTo(day: CalendarDate): Promise<void> {
    const cards = this.chosen;
    if (this.busy || cards.length === 0) return;
    this.run = { day, total: cards.length, moved: 0, failed: 0, over: false };
    let refused: unknown;
    await inTurns(cards, AT_ONCE, async (card) => {
      const moved = await this.#move(card, day).then(
        () => true,
        (error: unknown) => {
          if (isBackendError(error) && error.status === 401) refused ??= error;
          return false;
        },
      );
      if (moved) this.#chosen.delete(card.cardId);
      this.#count(moved ? 'moved' : 'failed');
    });
    // A session that is over, or a space that locked, is the workspace's to say.
    if (refused !== undefined) this.#store.workspace.report('save', refused);
    // The cards moved are still listed until today's list is read again.
    if (!this.#store.closed) await this.#store.load({ diaries: false });
    this.run = { ...this.run, over: true };
  }

  #count(as: 'moved' | 'failed'): void {
    if (this.run) this.run = { ...this.run, [as]: this.run[as] + 1 };
  }

  /** Moves one card from the due date it has now, refused if it changes meanwhile (`readAt`). */
  async #move(item: TodayCardItem, day: CalendarDate): Promise<void> {
    const { backend, regional } = this.#store.workspace;
    const board = this.#store.board(item.boardId)?.board;
    const due = board && dueDateOf(board.cardProperties, board.dueDatePropertyId);
    if (!due) throw new Error('the board of the card has no due date');
    const card = await backend.card(item.boardId, item.cardId);
    const was = parseDateValue(cardProperty(card, due.id));
    const value = formatDateValue(dueOn(was, day, regional.timeZone));
    if (!was.from || !value) throw new Error('the card is no longer due on a day');
    await backend.patchCard(item.boardId, item.cardId, {
      updatedProperties: { [due.id]: value },
      readAt: card.updatedAt,
    });
  }
}
