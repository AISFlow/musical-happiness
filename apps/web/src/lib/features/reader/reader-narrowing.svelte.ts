/**
 * What of the list is shown: all that was read of it, or the articles with highlights, or
 * those the words being typed name. The words the server was asked for narrow nothing here:
 * it looked in the texts, of which the list has none. The keys go through what is shown.
 */
import { narrowArticles } from '$lib/logic/reader-filter.ts';

import type { ReaderStore } from './reader-store.svelte.ts';

export class ReaderNarrowing {
  readonly #store: ReaderStore;
  /** Only the articles something is highlighted in. */
  highlighted = $state(false);
  /** The words in the search field: those asked for again as another list is chosen. */
  typed = $derived.by(() => this.#store.filter.q ?? '');
  /** The words typed and not asked for yet. */
  readonly unasked = $derived.by(() => {
    const words = this.typed.trim();
    return words === (this.#store.filter.q ?? '') ? '' : words;
  });
  readonly items = $derived.by(() =>
    narrowArticles(this.#store.items, this.highlighted, this.unasked),
  );

  constructor(store: ReaderStore) {
    this.#store = store;
  }
}
