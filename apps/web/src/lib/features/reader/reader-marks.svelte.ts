/**
 * The marks of the article shown: its star, whether it is archived, whether it was read.
 * The buttons over the article and the keys turn them over here, so that both mean the
 * same article.
 */
import { SvelteSet } from 'svelte/reactivity';

import type { ReaderItem } from '$lib/state/reader-types.ts';

import type { ReaderStore } from './reader-store.svelte.ts';

const FLAGS = { star: 'isStarred', archive: 'isArchived', read: 'isRead' } as const;
export type ReaderMark = keyof typeof FLAGS;

export class ReaderMarks {
  readonly #store: ReaderStore;
  /** The articles a mark is on its way for: pressed again meanwhile, it would be sent again. */
  readonly #going = new SvelteSet<string>();

  constructor(store: ReaderStore) {
    this.#store = store;
  }

  /**
   * Whether `item`, the article shown, may be marked: not while another one was chosen and is
   * being read, when a press could mean either, nor while a mark of it is on its way. That
   * opening an article marks it read does not count: it changes no other mark.
   */
  free(item: ReaderItem): boolean {
    return !this.#store.opening && !this.#going.has(item.id);
  }

  /** Turns a mark of `item` over; the item as it is then, or none where nothing was changed. */
  async turn(item: ReaderItem, mark: ReaderMark): Promise<ReaderItem | undefined> {
    if (!this.free(item)) return undefined;
    this.#going.add(item.id);
    const flag = FLAGS[mark];
    const changed = await this.#store.change(item, { [flag]: !item[flag] });
    this.#going.delete(item.id);
    return changed;
  }
}
