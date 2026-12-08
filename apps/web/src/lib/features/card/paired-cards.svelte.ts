/**
 * Lazily loads cards of target boards referenced by cross-board / two-way
 * relation properties on the currently open board, with stale-response guards
 * and reactive `cardKey` resolution.
 */
import { SvelteMap, SvelteSet } from 'svelte/reactivity';

import { formatCardKey } from '$lib/logic/card-numbers.ts';
import type { Card } from '$lib/logic/wire.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

const EMPTY_MAP: ReadonlyMap<string, Card> = new Map();

export class PairedBoardCards {
  readonly #byBoard = new SvelteMap<string, ReadonlyMap<string, Card>>();
  readonly #loading = new SvelteSet<string>();
  #generation = 0;

  /** Drops cached paired-board cards when navigating away from a board. */
  reset(): void {
    this.#generation += 1;
    this.#byBoard.clear();
    this.#loading.clear();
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
        this.#loading.has(targetId)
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
        .catch(() => {
          // Target board inaccessible or gone; keep empty map without retrying in a tight loop.
          if (gen === this.#generation) this.#byBoard.set(targetId, EMPTY_MAP);
        })
        .finally(() => {
          this.#loading.delete(targetId);
        });
    }
  }
}
