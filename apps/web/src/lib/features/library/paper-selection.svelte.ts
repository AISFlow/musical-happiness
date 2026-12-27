/**
 * The papers chosen to be compared, in the order chosen: each as it was last listed, so that
 * one stays chosen when a filter or another scope no longer lists it.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { LibraryItemView } from '$lib/state/library-types.ts';

import { paperKey } from './library-filter.ts';

export const COMPARE_MIN = 2;
export const COMPARE_MAX = 12;

export class PaperSelection {
  readonly #chosen = new SvelteMap<string, LibraryItemView>();
  readonly papers = $derived.by(() => [...this.#chosen.values()]);

  get full(): boolean {
    return this.#chosen.size >= COMPARE_MAX;
  }

  has(paper: LibraryItemView): boolean {
    return this.#chosen.has(paperKey(paper));
  }

  /** Chooses `paper`, unless as many are chosen as are compared at once; or leaves it out. */
  toggle(paper: LibraryItemView): void {
    const key = paperKey(paper);
    if (!this.#chosen.delete(key) && !this.full) this.#chosen.set(key, paper);
  }

  /** Takes the papers chosen as `listed` has them now: one that was shared may have a new key. */
  refresh(listed: readonly LibraryItemView[]): void {
    for (const paper of listed) {
      const chosen = this.#chosen.get(paperKey(paper));
      if (chosen && chosen !== paper) this.#chosen.set(paperKey(paper), paper);
    }
  }

  clear(): void {
    this.#chosen.clear();
  }
}
