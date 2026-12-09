/**
 * Lazily loads cards of target boards referenced by cross-board / two-way
 * relation properties on the currently open board (for its card dialog and its
 * table's relation cells), with stale-response guards
 * and reactive `cardKey` resolution. A board whose cards could not be read is
 * said (`workspace.report`), not cached as a board without cards, and is read
 * again once the open board changes (`reset`), not in a loop.
 */
import { SvelteMap, SvelteSet } from 'svelte/reactivity';

import { formatCardKey } from '$lib/logic/card-numbers.ts';
import type { Card } from '$lib/logic/wire.ts';

import type { BoardStore } from './board.svelte.ts';
import { isBackendError } from './problems.ts';
import type { Workspace } from './workspace.svelte.ts';

const EMPTY_MAP: ReadonlyMap<string, Card> = new Map();

export class PairedBoardCards {
  readonly #byBoard = new SvelteMap<string, ReadonlyMap<string, Card>>();
  readonly #loading = new SvelteSet<string>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a failure is no state to show: it only keeps `ensure` from asking again
  readonly #failed = new Set<string>();
  #generation = 0;
  /** The board whose relations `follow` read the cards of last. */
  #following: string | undefined;

  /**
   * Reads the cards of every board a relation of `board` is paired with, after letting
   * go of those read for another board: for a view that stays as its board changes.
   */
  follow(board: BoardStore): void {
    if (this.#following !== board.boardId) {
      this.#following = board.boardId;
      this.reset();
    }
    const ids = (board.board?.cardProperties ?? []).flatMap((template) =>
      template.type === 'relation' &&
      template.pairedBoardId &&
      template.pairedBoardId !== board.boardId
        ? [template.pairedBoardId]
        : [],
    );
    if (ids.length > 0) this.ensure(board.workspace, ids);
  }

  /** Drops cached paired-board cards when navigating away from a board. */
  reset(): void {
    this.#generation += 1;
    this.#byBoard.clear();
    this.#loading.clear();
    this.#failed.clear();
  }

  /** Whether cards for `boardId` are currently being fetched. */
  isLoading(boardId: string): boolean {
    return this.#loading.has(boardId);
  }

  /** Returns the loaded card map for `boardId`, or an empty map while loading. */
  cardsOf(boardId: string): ReadonlyMap<string, Card> {
    return this.#byBoard.get(boardId) ?? EMPTY_MAP;
  }

  /** Ensures cards for each distinct `boardIds` entry are fetched from `workspace.backend`. */
  ensure(workspace: Workspace, boardIds: readonly string[]): void {
    const gen = this.#generation;
    const seen: string[] = [];
    for (const targetId of boardIds) {
      if (
        !targetId ||
        seen.includes(targetId) ||
        this.#byBoard.has(targetId) ||
        this.#loading.has(targetId) ||
        this.#failed.has(targetId)
      ) {
        continue;
      }
      seen.push(targetId);
      this.#loading.add(targetId);
      void workspace.backend
        .cards(targetId)
        .then((cards) => {
          if (gen !== this.#generation) return;
          const prefix = workspace.containers.find((c) => c.id === targetId)?.cardIdPrefix;
          // eslint-disable-next-line svelte/prefer-svelte-reactivity -- immutable snapshot map per board
          const next = new Map<string, Card>();
          for (const card of cards) {
            if (card.fields.isTemplate) continue;
            const key = card.cardKey ?? formatCardKey(prefix, card.number);
            next.set(card.id, key ? { ...card, cardKey: key } : card);
          }
          this.#byBoard.set(targetId, next);
        })
        .catch((error: unknown) => {
          if (gen !== this.#generation) return;
          this.#failed.add(targetId);
          // A paired board in the trash, or one the reader may no longer see, is not
          // there (404): the pairing says so already. Any other failure is said.
          if (!(isBackendError(error) && error.status === 404)) workspace.report('load', error);
        })
        .finally(() => {
          // A load of before `reset` leaves the flag of a newer load of the board alone.
          if (gen === this.#generation) this.#loading.delete(targetId);
        });
    }
  }
}
