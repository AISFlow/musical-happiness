/**
 * Overdue cards of today's list chosen together and moved to another day, each
 * by its own change: one that is refused stays chosen, and the next press
 * tries it again and nothing else.
 *
 * What is chosen is a card due on the day the list shows. One that somebody
 * else has changed since is refused, and shown as it is now; if it is due on
 * another day by then, it is no longer the one that was chosen.
 */
import { SvelteSet } from 'svelte/reactivity';

import { dueDateOf } from '$lib/logic/board-insights-completion.ts';
import { dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { dueDay, dueOn } from '$lib/logic/today-reschedule.ts';
import {
  cardProperty,
  formatDateValue,
  parseDateValue,
  type Container,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';
import { accessOf, containerOnly } from '$lib/state/authority-types.ts';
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

const choiceOf = (card: TodayCardItem): string => `${card.cardId} ${card.dueDate}`;

const dueOfBoard = (board: Container): PropertyTemplate | undefined =>
  dueDateOf(board.cardProperties, board.dueDatePropertyId);

export class OverdueBatch {
  readonly #store: TodayHubStore;
  /** The cards chosen, each with the day it was due on (`choiceOf`). */
  readonly #chosen = new SvelteSet<string>();
  /** The batch under way, or the last one. */
  run = $state.raw<BatchRun | undefined>(undefined);

  /** The overdue cards, those that cannot be moved with them. */
  readonly overdue = $derived.by(() =>
    (this.#store.data?.cards ?? []).filter((card) => card.overdueDays > 0),
  );
  readonly movable = $derived.by(() => this.overdue.filter((card) => this.canMove(card)));
  readonly chosen = $derived.by(() => this.movable.filter((card) => this.isChosen(card)));

  constructor(store: TodayHubStore) {
    this.#store = store;
  }

  get busy(): boolean {
    return this.run !== undefined && !this.run.over;
  }

  /** Whether the reader may change when `card` is due: its board was read, and takes their changes. */
  canMove(card: TodayCardItem): boolean {
    const read = this.#store.board(card.boardId);
    return read !== undefined && read.canEdit && dueOfBoard(read.board) !== undefined;
  }

  isChosen(card: TodayCardItem): boolean {
    return this.#chosen.has(choiceOf(card));
  }

  choose(card: TodayCardItem, chosen: boolean): void {
    if (chosen) this.#chosen.add(choiceOf(card));
    else this.#chosen.delete(choiceOf(card));
  }

  chooseAll(): void {
    for (const card of this.movable) this.#chosen.add(choiceOf(card));
  }

  clear(): void {
    this.#chosen.clear();
  }

  /** The time zone the reader's days are in. */
  get timeZone(): string {
    return this.#store.workspace.regional.timeZone;
  }

  /** Moves the chosen cards so that they are due on `day`. */
  async moveTo(day: CalendarDate): Promise<void> {
    const cards = this.chosen;
    if (this.busy || cards.length === 0) return;
    this.run = { day, total: cards.length, moved: 0, failed: 0, over: false };
    let refused: unknown;
    const dueOf = this.#dues();
    await inTurns(cards, AT_ONCE, async (card) => {
      let moved = false;
      try {
        await this.#move(card, day, await dueOf(card.boardId));
        moved = true;
      } catch (error) {
        if (isBackendError(error) && error.status === 401) refused ??= error;
      }
      if (moved) this.#chosen.delete(choiceOf(card));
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

  /**
   * Reads what the cards of a board are due by, once for each board and as it says now; the
   * hub knows the board so from then on. Refused where the list was made by another property.
   */
  #dues(): (boardId: string) => Promise<PropertyTemplate> {
    const { backend } = this.#store.workspace;
    const read = async (boardId: string): Promise<PropertyTemplate> => {
      const listed = this.#store.board(boardId)?.board;
      const loaded = await backend.container(boardId);
      const { canEdit, canManageProperties } = accessOf(loaded);
      const board = containerOnly(loaded);
      this.#store.boards = this.#store.boards.map((one) =>
        one.board.id === boardId ? { board, canEdit, canChooseDone: canManageProperties } : one,
      );
      const due = dueOfBoard(board);
      if (!due || !listed || dueOfBoard(listed)?.id !== due.id) {
        throw new Error('the list was made by another due date than the board has');
      }
      return due;
    };
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing on the screen reads it
    const asked = new Map<string, Promise<PropertyTemplate>>();
    return (boardId) => {
      const due = asked.get(boardId) ?? read(boardId);
      asked.set(boardId, due);
      return due;
    };
  }

  /**
   * Moves one card that is still as the list has it: the change says which version it is of
   * (`readAt`), so one made between the two requests refuses it too.
   */
  async #move(item: TodayCardItem, day: CalendarDate, due: PropertyTemplate): Promise<void> {
    const { backend } = this.#store.workspace;
    const { timeZone } = this;
    const card = await backend.card(item.boardId, item.cardId);
    if (card.updatedAt !== item.updatedAt) throw new Error('the card changed meanwhile');
    const was = parseDateValue(cardProperty(card, due.id));
    const wasDue = dueDay(was, timeZone, due.deadlineTzMode);
    if (!wasDue || wasDue >= dateOfInstant(Date.now(), timeZone)) {
      throw new Error('the card is not overdue any more');
    }
    const value = formatDateValue(dueOn(was, day, timeZone, due.deadlineTzMode));
    if (!value) throw new Error('the day is none a card can be due on');
    await backend.patchCard(item.boardId, item.cardId, {
      updatedProperties: { [due.id]: value },
      readAt: item.updatedAt,
    });
  }
}
