/**
 * What a reader marked in each of the papers compared (`listAnnotations`), read a few papers
 * at a time. One that cannot be read is told by itself, and leaves the others as they are.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { MarkSummary, PaperMark, PaperMarks } from '$lib/logic/paper-compare.ts';
import type { LibraryItemView } from '$lib/state/library-types.ts';
import type { LibraryStore } from '$lib/state/library.svelte.ts';

import { paperKey } from './library-filter.ts';

/** How many papers are read at a time. */
const AT_ONCE = 4;
/** The most annotations one request gives, and the most requests for one paper. */
const PAGE = 200;
const PAGES_MAX = 10;

export class ComparedMarks {
  readonly #read = new SvelteMap<string, PaperMarks>();

  of(paper: LibraryItemView): PaperMarks {
    return this.#read.get(paperKey(paper)) ?? 'reading';
  }

  /** Has every paper read anew: its reader may have marked more since. */
  forget(): void {
    this.#read.clear();
  }

  /** Reads the marks of those of `papers` that were not read yet, or failed. */
  async read(
    papers: readonly LibraryItemView[],
    store: LibraryStore,
    summary: (marks: readonly PaperMark[], more: boolean) => MarkSummary,
    signal: AbortSignal,
  ): Promise<void> {
    const waiting = papers.filter((paper) => typeof this.of(paper) === 'string');
    const tell = (paper: LibraryItemView, marks: PaperMarks): void => {
      if (!signal.aborted) this.#read.set(paperKey(paper), marks);
    };
    for (const paper of waiting) tell(paper, 'reading');
    const readNext = async (): Promise<void> => {
      for (let paper = waiting.shift(); paper && !signal.aborted; paper = waiting.shift()) {
        try {
          const { marks, more } = await this.#marksOf(paper, store, signal);
          tell(paper, summary(marks, more));
        } catch {
          tell(paper, 'failed');
        }
      }
    };
    await Promise.all(Array.from({ length: AT_ONCE }, readNext));
  }

  async #marksOf(
    { ownerId, libraryId, itemKey }: LibraryItemView,
    store: LibraryStore,
    signal: AbortSignal,
  ): Promise<{ marks: PaperMark[]; more: boolean }> {
    const marks: PaperMark[] = [];
    let after: string | undefined;
    for (let page = 0; page < PAGES_MAX; page += 1) {
      const query = { libraryId, itemKey, limit: PAGE, ...(after ? { after } : {}) };
      const { annotations, nextCursor } = await store.listAnnotations(query, signal);
      // Another member's library may have the paper by the same key: theirs is another row. The
      // server takes no owner to ask for, so theirs may fill what is read: `more` tells it.
      marks.push(...annotations.filter((one) => one.ownerId === ownerId));
      if (!nextCursor) return { marks, more: false };
      after = nextCursor;
    }
    return { marks, more: true };
  }
}
