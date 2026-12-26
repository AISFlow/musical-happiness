/**
 * The papers the library's screen lists: those the store read (`LibraryStore.items`, the
 * first hundred), narrowed and ordered as the reader chose. A choice is of the whole
 * library, so the rest of it is read when one is made, and what has notes when that is
 * asked: neither before. The screen runs the two readings (`restAfter`, `needsNotes`)
 * and stops them with a signal.
 */
import type { LibraryAnnotation, LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import type { LibraryStore } from '$lib/state/library.svelte.ts';

import {
  isFiltering,
  joined,
  keysOf,
  listedPapers,
  NO_FILTER,
  yearsDiffer,
  yearsOf,
  type PaperFilter,
  type PaperSort,
} from './library-filter.ts';

/** The most papers, and the most annotations, one request gives. */
const PAGE = 200;
/** How often a list that changes while it is read is read again from its start. */
const RESTARTS_MAX = 3;
/** The most requests of one reading: ten thousand papers, or annotations. */
const PAGES_MAX = 50;
/** How many papers are listed at a time. */
const ROWS = 100;

/** How far a reading came: to the end, to {@link PAGES_MAX}, or to a request that failed. */
type Reach = 'end' | 'bound' | 'failed';

interface Whole {
  /** The store's papers these go on from: once it reads its list again, these are out of date. */
  readonly after: readonly LibraryItemView[];
  /** All that was read, the store's own among them. */
  readonly papers: readonly LibraryItemView[];
  readonly reach: Reach;
}

interface Notes {
  readonly keys: ReadonlySet<string>;
  readonly reach: Reach;
}

export class LibraryPapers {
  readonly #store: LibraryStore;
  readonly #loadApi: () => Promise<LibraryApi>;
  readonly #locale: () => string;

  #filter = $state.raw<PaperFilter>(NO_FILTER);
  #sort = $state<PaperSort>('updated');
  #most = $state(ROWS);
  /** The reader went on past the papers the store read. */
  #wentOn = $state(false);
  #read = $state.raw<Whole | undefined>(undefined);
  #notes = $state.raw<Notes | undefined>(undefined);

  readonly #rest = $derived.by(() =>
    this.#read?.after === this.#store.items ? this.#read : undefined,
  );
  readonly #papers = $derived.by<readonly LibraryItemView[]>(
    () => this.#rest?.papers ?? this.#store.items,
  );

  /** The papers chosen, in the order chosen, and how many there are to choose from. */
  readonly listed = $derived.by(() =>
    listedPapers(
      this.#papers,
      this.#filter,
      this.#sort,
      this.#locale(),
      this.#notes?.keys ?? keysOf([]),
    ),
  );
  readonly rows = $derived.by(() => this.listed.slice(0, this.#most));
  readonly years = $derived.by(() => yearsOf(this.#papers));
  /** Whether a year is worth choosing, as far as is known. */
  readonly yearsDiffer = $derived.by(() => this.#unread || yearsDiffer(this.#papers));

  /** Whether the library goes on past what was read of it. */
  readonly #unread = $derived.by(
    () =>
      this.#store.listStatus === 'ready' &&
      this.#store.total > this.#store.items.length &&
      !this.#rest,
  );
  /** The papers the rest of the library is to be read after; undefined when it need not be. */
  readonly restAfter = $derived.by(() => {
    const wanted = this.#wentOn || this.#sort !== 'updated' || isFiltering(this.#filter);
    return wanted && this.#unread ? this.#store.items : undefined;
  });
  readonly needsNotes = $derived.by(() => this.#filter.notes && !this.#notes);

  constructor(store: LibraryStore, loadApi: () => Promise<LibraryApi>, locale: () => string) {
    this.#store = store;
    this.#loadApi = loadApi;
    this.#locale = locale;
  }

  get filter(): PaperFilter {
    return this.#filter;
  }

  get sort(): PaperSort {
    return this.#sort;
  }

  get total(): number {
    return this.#store.total;
  }

  /** How many papers the reader's choice leaves: of no filter all there are, read or not. */
  get count(): number {
    return this.#unread && !isFiltering(this.#filter) ? this.total : this.listed.length;
  }

  /** How many papers were read, where the reading of the rest ended before its end. */
  get cutAt(): number | undefined {
    return this.#rest && this.#rest.reach !== 'end' ? this.#papers.length : undefined;
  }

  /** Whether not all notes were read, and a paper with some may be missing. */
  get notesCut(): boolean {
    return this.#filter.notes && this.#notes !== undefined && this.#notes.reach !== 'end';
  }

  /** Whether a reading that {@link listed} needs failed: papers may be missing from it. */
  get failed(): boolean {
    return this.#rest?.reach === 'failed' || (this.notesCut && this.#notes?.reach === 'failed');
  }

  /** Whether papers are left below the rows, read or not. */
  get more(): boolean {
    return this.listed.length > this.#most || (this.#unread && !this.restAfter);
  }

  choose(change: Partial<PaperFilter>): void {
    this.#filter = { ...this.#filter, ...change };
    this.toStart();
  }

  order(sort: PaperSort): void {
    this.#sort = sort;
    this.toStart();
  }

  toStart(): void {
    this.#most = ROWS;
    this.#wentOn = false;
  }

  showMore(): void {
    this.#most += ROWS;
    this.goOn();
  }

  /** Has the rest of the library read, though no filter or order asks for it. */
  goOn(): void {
    this.#wentOn = true;
  }

  /** Has what failed read again. */
  retry(): void {
    if (this.#rest?.reach === 'failed') {
      this.#read = undefined;
      this.goOn();
    }
    if (this.#notes?.reach === 'failed') this.#notes = undefined;
  }

  /**
   * Reads the rest of the library where it was not, so that {@link listed} is of all of
   * it. False when it is not: the reading failed, or the list was left for another.
   */
  async readWhole(signal: AbortSignal): Promise<boolean> {
    const { items } = this.#store;
    if (this.#unread) await this.readRest(items, signal);
    return !signal.aborted && items === this.#store.items && !this.failed;
  }

  /**
   * Reads the papers after `first`, the store's own, until `signal` stops it. The server
   * gives them by place, so each page starts at the last paper read: where that is no
   * longer there, or there are fewer papers than the server counts, the list is read again.
   */
  async readRest(first: readonly LibraryItemView[], signal: AbortSignal): Promise<void> {
    const { workspaceId, scope } = this.#store;
    let papers = first;
    let restarts = 0;
    const reach = await this.#pages(signal, async (api) => {
      const offset = Math.max(papers.length - 1, 0);
      const page = await api.listItems(workspaceId, { scope, limit: PAGE, offset }, signal);
      const longer = joined(papers, page.items);
      const isStuck = longer?.length === papers.length && papers.length < page.total;
      if (!longer || isStuck || longer.length > page.total) {
        restarts += 1;
        if (restarts > RESTARTS_MAX) throw new Error('the library changes faster than it is read');
        papers = [];
        return true;
      }
      papers = longer;
      return papers.length < page.total;
    });
    // Of a reading that failed as it began again, the store's papers are more.
    if (papers.length < first.length && reach !== 'end') papers = first;
    if (!signal.aborted) this.#read = { after: first, papers, reach };
  }

  /** Reads which papers have notes or highlights, until `signal` stops it. */
  async readNotes(signal: AbortSignal): Promise<void> {
    const annotations: LibraryAnnotation[] = [];
    let after: string | undefined;
    const reach = await this.#pages(signal, async () => {
      const page = await this.#store.listAnnotations(
        { limit: PAGE, ...(after ? { after } : {}) },
        signal,
      );
      annotations.push(...page.annotations);
      after = page.nextCursor ?? undefined;
      return after !== undefined;
    });
    if (!signal.aborted) this.#notes = { keys: keysOf(annotations), reach };
  }

  /** Runs `next`, which says whether more is left, page after page; a failure ends it and is told. */
  async #pages(signal: AbortSignal, next: (api: LibraryApi) => Promise<boolean>): Promise<Reach> {
    try {
      const api = await this.#loadApi();
      for (let page = 0; page < PAGES_MAX && !signal.aborted; page += 1) {
        if (!(await next(api))) return 'end';
      }
      return 'bound';
    } catch {
      return 'failed';
    }
  }
}
