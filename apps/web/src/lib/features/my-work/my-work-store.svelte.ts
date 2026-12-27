/**
 * The cards of the boards of one workspace, for one reader's visit of their work: read by
 * my-work-read.ts, and changed from here.
 *
 * A change shows at once and is taken back if it fails. Nothing here watches the boards, so
 * each is sent with when its card was read (`readAt`): a card changed since is refused by the
 * server rather than written over, and its board is read again. Answers that come after the
 * visit, or after a newer reading, are dropped.
 */
import { SvelteSet } from 'svelte/reactivity';

import type { WorkPatch } from '$lib/logic/my-work-actions.ts';
import { workItems, type WorkBoard, type WorkItem } from '$lib/logic/my-work.ts';
import {
  cardProperty,
  cardRecurrence,
  type Card,
  type Container,
  type PropertyValue,
} from '$lib/logic/wire.ts';
import { applyCardPatch } from '$lib/state/patches.ts';
import { isBackendError, isSignedOut } from '$lib/state/problems.ts';
import { assignedIds } from '$lib/state/user-names.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import {
  boardsOf,
  fitting,
  isRefused,
  readBoard,
  readBoards,
  WORK_LIMITS,
  type BoardRead,
} from './my-work-read.ts';

/** The statuses that say a board, or a card of it, is no longer as it was read. */
const CHANGED = [403, 404, 409];

/** One board read: a change of a card reckons its board anew, and no other. */
class BoardWork implements BoardRead {
  readonly on: WorkBoard;
  cards = $state.raw<readonly Card[]>([]);
  readonly items: readonly WorkItem[];

  constructor({ on, cards }: BoardRead, timeZone: () => string) {
    this.on = on;
    this.cards = cards;
    this.items = $derived(workItems(this.on, this.cards, timeZone()));
  }

  has(card: Card): boolean {
    return this.cards.includes(card);
  }

  /** Shows `card` in place of the one there, unless that one is newer. */
  put(card: Card): void {
    const older = (one: Card): boolean => one.id === card.id && one.updatedAt <= card.updatedAt;
    this.cards = this.cards.map((one) => (older(one) ? card : one));
  }
}

export class MyWorkStore {
  readonly #workspace: Workspace;
  readonly #workspaceId: string;
  #over = false;
  /** The reading in progress: another one ends it. */
  #reading = new AbortController();
  /** The cards written since the last reading began, which it may have as they were. */
  #written: readonly Card[] = [];
  /** What the property of done of a card was before it was done here, by card. */
  #before: Readonly<Record<string, PropertyValue | undefined>> = {};

  status = $state<'loading' | 'ready' | 'failed'>('loading');
  /** Reading, for the first time or again; of the boards `asked` for, those `answered`. */
  busy = $state(false);
  asked = $state(0);
  answered = $state(0);
  /** Boards past what is read. */
  boardsLeft = $state(0);
  /** Cards were left out of the boards read. */
  cardsLeft = $state(false);
  /** The boards that could not be read. */
  failed = $state.raw<readonly Container[]>([]);
  /** The cards with a change on its way. */
  readonly saving = new SvelteSet<string>();

  #boards = $state.raw<readonly BoardWork[]>([]);
  readonly boards = $derived(this.#boards.map(({ on }) => on.board));
  readonly items = $derived(this.#boards.flatMap(({ items }) => items));

  constructor(workspace: Workspace, workspaceId: string) {
    this.#workspace = workspace;
    this.#workspaceId = workspaceId;
  }

  /** Asks for no more boards, and drops the answers still to come. */
  stop(): void {
    this.#reading.abort();
  }

  dispose(): void {
    this.#over = true;
    this.stop();
  }

  /**
   * Reads every board, what is shown staying until they are read; or again those that
   * `failed`, beside the ones that did not.
   */
  async load(which: 'all' | 'failed' = 'all'): Promise<void> {
    if (this.#over) return;
    this.stop();
    const { signal } = (this.#reading = new AbortController());
    this.#written = [];
    const all = boardsOf(this.#workspace, this.#workspaceId);
    const wanted = all.slice(0, WORK_LIMITS.boards);
    const retried = which === 'failed' ? this.failed.map(({ id }) => id) : undefined;
    const asked = retried ? wanted.filter(({ id }) => retried.includes(id)) : wanted;
    this.busy = true;
    this.asked = asked.length;
    this.answered = 0;
    if (this.#boards.length === 0) this.status = 'loading';

    const { read, failed, unread } = await readBoards(this.#workspace.backend, asked, {
      had: retried ? this.#boards.reduce((sum, { cards }) => sum + cards.length, 0) : 0,
      signal,
      onAnswer: () => {
        this.answered += 1;
      },
      onError: (error) => {
        if (isSignedOut(error)) this.#workspace.report('load', error);
      },
    });
    if (signal.aborted) return;
    this.busy = false;
    this.failed = failed;
    this.boardsLeft = (retried ? this.boardsLeft : all.length - wanted.length) + unread;
    const cut = this.#show(wanted, retried ? [...this.#boards, ...read] : read);
    // What was left out of the boards kept still is.
    this.cardsLeft = cut || (retried !== undefined && this.cardsLeft);
    this.status = this.#boards.length === 0 && failed.length > 0 ? 'failed' : 'ready';
  }

  /** Shows what was read, with what was written meanwhile; whether that left cards out. */
  #show(wanted: readonly Container[], read: readonly BoardRead[]): boolean {
    const { shown, cut } = fitting(wanted, read);
    this.#boards = shown.map((one) => new BoardWork(one, () => this.#workspace.regional.timeZone));
    for (const card of this.#written) for (const board of this.#boards) board.put(card);
    this.#learn(shown);
    return cut;
  }

  /** The names of everybody the cards are set to; one that cannot be read is shown as unknown. */
  #learn(boards: readonly BoardRead[]): void {
    const ids = boards.flatMap(({ on, cards }) => assignedIds(cards, on.people));
    this.#workspace.learnUsers(ids).catch((error: unknown) => {
      if (isSignedOut(error)) this.#workspace.report('load', error);
      else console.warn('the names of the people of these cards were not read', error);
    });
  }

  #board(boardId: string): BoardWork | undefined {
    return this.#boards.find(({ on }) => on.board.id === boardId);
  }

  /** What the card's property of done was before it was done here, to go back to. */
  before(cardId: string): PropertyValue | undefined {
    return this.#before[cardId];
  }

  /** Sends a change of a card, one at a time, shown at once and taken back if it fails. */
  async change(item: WorkItem, patch: WorkPatch): Promise<void> {
    const { card, on } = item;
    if (!on.canEdit || this.#over || this.saving.has(card.id)) return;
    const boardId = on.board.id;
    const shown = applyCardPatch(card, patch);
    this.saving.add(card.id);
    this.#board(boardId)?.put(shown);
    const again = await this.#send(item, shown, patch);
    this.saving.delete(card.id);
    if (again) await this.#readAgain(boardId);
  }

  /** Whether the board is to be read again: more of it changed than the card sent. */
  async #send({ card, on, done }: WorkItem, shown: Card, patch: WorkPatch): Promise<boolean> {
    const boardId = on.board.id;
    const asked = { ...patch, readAt: card.updatedAt };
    try {
      const saved = await this.#workspace.backend.patchCard(boardId, card.id, asked);
      if (this.#over) return false;
      this.#written = [...this.#written, saved];
      this.#board(boardId)?.put(saved);
      const doneBy = done ? undefined : on.doneBy?.id;
      if (doneBy === undefined || patch.updatedProperties?.[doneBy] === undefined) return false;
      this.#before = { ...this.#before, [card.id]: cardProperty(card, doneBy) };
      // Done, a card that repeats may have made its next one.
      return cardRecurrence(card) !== undefined;
    } catch (error) {
      if (this.#over) return false;
      const board = this.#board(boardId);
      // Read again meanwhile, it is as the server has it.
      if (board?.has(shown)) board.put(card);
      this.#workspace.report('save', error);
      return isBackendError(error) && CHANGED.includes(error.status);
    }
  }

  /** One board read again in its place, or gone from the list if the reader may no longer. */
  async #readAgain(boardId: string): Promise<void> {
    const { signal } = this.#reading;
    let read: BoardRead | undefined;
    try {
      read = await readBoard(this.#workspace.backend, boardId);
    } catch (error) {
      if (signal.aborted) return;
      if (!isRefused(error)) {
        this.#workspace.report('load', error);
        return;
      }
    }
    // A reading of every board since then has it newer.
    if (signal.aborted) return;
    const boards = this.#boards.flatMap<BoardRead>((one) =>
      one.on.board.id === boardId ? (read ?? []) : one,
    );
    const wanted = boards.map(({ on }) => on.board);
    if (this.#show(wanted, boards)) this.cardsLeft = true;
  }
}
