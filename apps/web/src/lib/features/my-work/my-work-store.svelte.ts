/**
 * The cards of the boards of one workspace, for one reader's visit of their work: read by
 * my-work-read.ts, and changed from here.
 *
 * A change shows at once and is taken back if it fails. Nothing here watches the boards, so
 * each is sent with when its card was read (`readAt`): a card changed since is refused by the
 * server rather than written over, and its board is read again. Of the readings of a board
 * the one asked for last counts (`Askings`); what comes after the visit is dropped.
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
import { isBackendError } from '$lib/state/problems.ts';
import { assignedIds } from '$lib/state/user-names.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import {
  askBoard,
  Askings,
  boardsOf,
  fitting,
  readBoards,
  WORK_LIMITS,
  type BoardRead,
} from './my-work-read.ts';

/** The refusals that say a board, or a card of it, is no longer as it was read. */
const CHANGED = [403, 404, 409];

/**
 * Whether a board may be other than it is shown after a change of it failed: it was changed
 * meanwhile, or the change may have been written though no answer said so.
 */
const isUnsettled = (error: unknown): boolean =>
  !isBackendError(error) ||
  error.status === 0 ||
  error.status >= 500 ||
  CHANGED.includes(error.status);

const sizeOf = (boards: readonly BoardRead[]): number =>
  boards.reduce((sum, { cards }) => sum + cards.length, 0);

/** One board read: a change of a card reckons its board anew, and no other. */
class BoardWork implements BoardRead {
  readonly on: WorkBoard;
  readonly cut: boolean;
  cards = $state.raw<readonly Card[]>([]);
  readonly items: readonly WorkItem[];

  constructor({ on, cards, cut }: BoardRead, timeZone: () => string) {
    this.on = on;
    this.cut = cut;
    this.cards = cards;
    this.items = $derived(workItems(this.on, this.cards, timeZone()));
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
  readonly #askings = new Askings();
  #over = false;
  /** Aborted when the reader goes: every reading of the visit is given up with it. */
  #visit = new AbortController();
  /** Each card changed here as it was last put, which a reading asked for before may have older. */
  #written: Readonly<Record<string, { readonly boardId: string; readonly card: Card }>> = {};
  /** What the property of done of a card was before it was done here, by card. */
  #before: Readonly<Record<string, PropertyValue | undefined>> = {};

  status = $state<'loading' | 'ready' | 'failed'>('loading');
  /** Reading, for the first time or again; of the boards `asked` for, those `answered`. */
  busy = $state(false);
  asked = $state(0);
  answered = $state(0);
  /** Boards there are that were not asked for. */
  boardsLeft = $state(0);
  /** The boards that could not be read. */
  failed = $state.raw<readonly Container[]>([]);
  /** The cards with a change on its way. */
  readonly saving = new SvelteSet<string>();

  #boards = $state.raw<readonly BoardWork[]>([]);
  readonly boards = $derived(this.#boards.map(({ on }) => on.board));
  readonly items = $derived(this.#boards.flatMap(({ items }) => items));
  /** Cards were left out of the boards read. */
  readonly cardsLeft = $derived(this.#boards.some(({ cut }) => cut));

  constructor(workspace: Workspace, workspaceId: string) {
    this.#workspace = workspace;
    this.#workspaceId = workspaceId;
  }

  /** Gives up what is being read. */
  stop(): void {
    this.#visit.abort();
    this.busy = false;
  }

  dispose(): void {
    this.#over = true;
    this.stop();
  }

  /**
   * Reads every board, what is shown staying until they are read; or again those that
   * `failed`, beside the others. Nothing while a reading is on its way: the boards that
   * failed are among those it asks for.
   */
  async load(which: 'all' | 'failed' = 'all'): Promise<void> {
    if (this.#over || this.busy) return;
    if (this.#visit.signal.aborted) this.#visit = new AbortController();
    const { signal } = this.#visit;
    const again = which === 'failed';
    const all = boardsOf(this.#workspace, this.#workspaceId);
    const asked = again
      ? all.filter(({ id }) => this.failed.some((one) => one.id === id))
      : all.slice(0, WORK_LIMITS.boards);
    const began = this.#askings.next();
    this.busy = true;
    this.asked = asked.length;
    this.answered = 0;
    if (this.#boards.length === 0) this.status = 'loading';

    const answers = await readBoards(this.#workspace.backend, asked, {
      had: again ? sizeOf(this.#boards) : 0,
      askings: this.#askings,
      signal,
      onAnswer: (answer) => {
        if (signal.aborted) return;
        this.answered += 1;
        if (answer.outcome === 'failed') this.#workspace.ends(answer.error, true);
      },
    });
    if (signal.aborted) return;
    this.busy = false;
    // Beside those retried the others stay, and so does a board read again since this began.
    const standing = this.#boards.filter(
      ({ on }) => again || this.#askings.isSince(on.board.id, began),
    );
    const failed = asked.filter(({ id }) => {
      const answer = answers.find(({ board }) => board.id === id);
      // One there was no room to retry has failed still.
      return answer ? answer.outcome === 'failed' : again;
    });
    this.#show(this.#askings.settle(standing, answers), failed);
    this.status = this.#boards.length === 0 && this.failed.length > 0 ? 'failed' : 'ready';
  }

  /** Shows the boards `kept`, with what was written here since; the others are failed or left. */
  #show(kept: ReadonlyMap<string, BoardRead>, failed: readonly Container[] = this.failed): void {
    const all = boardsOf(this.#workspace, this.#workspaceId);
    const shown = fitting(all, kept);
    this.#boards = shown.map((one) => new BoardWork(one, () => this.#workspace.regional.timeZone));
    for (const { boardId, card } of Object.values(this.#written)) this.#board(boardId)?.put(card);
    const missing = all.filter(({ id }) => !kept.has(id) && !this.#askings.isRefused(id));
    this.failed = missing.filter(({ id }) => failed.some((one) => one.id === id));
    this.boardsLeft = missing.length - this.failed.length;
    this.#learn(shown);
  }

  /** The names of everybody the cards are set to; one that cannot be read is shown as unknown. */
  #learn(boards: readonly BoardRead[]): void {
    const ids = boards.flatMap(({ on, cards }) => assignedIds(cards, on.people));
    this.#workspace.learnUsers(ids).catch((error: unknown) => {
      if (this.#workspace.ends(error, true)) return;
      console.warn('the names of the people of these cards were not read', error);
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
    this.saving.add(card.id);
    this.#put(on.board.id, applyCardPatch(card, patch));
    const again = await this.#send(item, patch);
    this.saving.delete(card.id);
    if (again) await this.#readAgain(on.board);
  }

  /** Shows a card as it was changed here, now and in a reading still to come that has it older. */
  #put(boardId: string, card: Card): void {
    this.#written = { ...this.#written, [card.id]: { boardId, card } };
    this.#board(boardId)?.put(card);
  }

  /** Whether the board is to be read again: more of it may have changed than is shown. */
  async #send({ card, on, done }: WorkItem, patch: WorkPatch): Promise<boolean> {
    const boardId = on.board.id;
    const asked = { ...patch, readAt: card.updatedAt };
    try {
      const saved = await this.#workspace.backend.patchCard(boardId, card.id, asked);
      if (this.#over) return false;
      this.#put(boardId, saved);
      const doneBy = done ? undefined : on.doneBy?.id;
      if (doneBy === undefined || patch.updatedProperties?.[doneBy] === undefined) return false;
      this.#before = { ...this.#before, [card.id]: cardProperty(card, doneBy) };
      // Done, a card that repeats may have made its next one.
      return cardRecurrence(card) !== undefined;
    } catch (error) {
      // Said to a reader who has left too: they saw it done.
      this.#workspace.report('save', error);
      if (this.#over) return false;
      this.#put(boardId, card);
      return isUnsettled(error);
    }
  }

  /** One board read again in its place, or gone from the list if the reader may no longer. */
  async #readAgain(board: Container): Promise<void> {
    const { signal } = this.#visit;
    const others = this.#boards.filter(({ on }) => on.board.id !== board.id);
    const answer = await askBoard(this.#workspace.backend, board, {
      turn: this.#askings.next(),
      room: WORK_LIMITS.cards - sizeOf(others),
      signal,
    });
    if (signal.aborted) return;
    if (answer.outcome === 'failed') this.#workspace.report('load', answer.error);
    else this.#show(this.#askings.settle(this.#boards, [answer]));
  }
}
