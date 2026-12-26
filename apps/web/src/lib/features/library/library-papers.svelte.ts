/**
 * The papers the library's screen lists: those the store read (`LibraryStore.items`, the
 * first hundred), narrowed and ordered as the reader chose. A choice is of the whole
 * library, so the rest of it is read when one is made, and what has notes when that is
 * asked: neither before. The screen runs the two readings (`restAfter`, `needsNotes`)
 * and stops them with a signal.
 */
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import type { LibraryStore } from '$lib/state/library.svelte.ts';

import {
  isFiltering,
  listedPapers,
  NO_FILTER,
  paperKey,
  yearsOf,
  type PaperFilter,
  type PaperSort,
} from './library-filter.ts';

/** The most papers, and the most annotations, one request gives. */
const PAGE = 200;
/** The most requests of one reading: ten thousand papers, or annotations. */
const PAGES_MAX = 50;
/** How many papers are listed at a time. */
const ROWS = 100;

/** How far a reading came: to the end, to {@link PAGES_MAX}, or to a request that failed. */
type Reach = 'end' | 'bound' | 'failed';

interface Rest {
  /** The store's papers these follow: once it reads its list again, these are out of date. */
  readonly after: readonly LibraryItemView[];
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
  #sort = $state<PaperSort>('added');
  #most = $state(ROWS);
  /** The reader went on past the papers the store read. */
  #wentOn = $state(false);
  #read = $state.raw<Rest | undefined>(undefined);
  #notes = $state.raw<Notes | undefined>(undefined);

  readonly #rest = $derived.by(() =>
    this.#read?.after === this.#store.items ? this.#read : undefined,
  );
  readonly #papers = $derived.by<readonly LibraryItemView[]>(() =>
    this.#rest ? [...this.#store.items, ...this.#rest.papers] : this.#store.items,
  );

  /** The papers chosen, in the order chosen, and how many there are to choose from. */
  readonly listed = $derived.by(() =>
    listedPapers(
      this.#papers,
      this.#filter,
      this.#sort,
      this.#locale(),
      this.#notes?.keys ?? new Set(),
    ),
  );
  readonly rows = $derived.by(() => this.listed.slice(0, this.#most));
  readonly years = $derived.by(() => yearsOf(this.#papers));

  /** The papers the rest of the library is to be read after; undefined when it need not be. */
  readonly restAfter = $derived.by(() => {
    const { items, listStatus, total } = this.#store;
    const wanted = this.#wentOn || this.#sort !== 'added' || isFiltering(this.#filter);
    const missing = listStatus === 'ready' && total > items.length && !this.#rest;
    return wanted && missing ? items : undefined;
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

  /** How many papers were read, where the reading of the rest ended before its end. */
  get cutAt(): number | undefined {
    return this.#rest && this.#rest.reach !== 'end' ? this.#papers.length : undefined;
  }

  /** Whether not all notes were read, and a paper with some may be missing. */
  get notesCut(): boolean {
    return this.#filter.notes && this.#notes !== undefined && this.#notes.reach !== 'end';
  }

  get failed(): boolean {
    return this.#rest?.reach === 'failed' || (this.notesCut && this.#notes?.reach === 'failed');
  }

  /** Whether papers are left below the rows, read or not. */
  get more(): boolean {
    const unread = !this.#rest && this.total > this.#store.items.length;
    return this.listed.length > this.#most || (unread && !this.restAfter);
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
    this.#wentOn = true;
  }

  /** Has what failed read again. */
  retry(): void {
    if (this.#rest?.reach === 'failed') this.#read = undefined;
    if (this.#notes?.reach === 'failed') this.#notes = undefined;
  }

  /** Reads the papers after `first`, the store's own, until `signal` stops it. */
  async readRest(first: readonly LibraryItemView[], signal: AbortSignal): Promise<void> {
    const { workspaceId, scope } = this.#store;
    const seen = new Set(first.map(paperKey));
    const papers: LibraryItemView[] = [];
    let offset = first.length;
    const reach = await this.#pages(signal, async (api) => {
      const page = await api.listItems(workspaceId, { scope, limit: PAGE, offset }, signal);
      offset += page.items.length;
      // A paper changed since moves up the server's list, and another down a page: into the next.
      for (const paper of page.items) {
        if (seen.has(paperKey(paper))) continue;
        seen.add(paperKey(paper));
        papers.push(paper);
      }
      return page.items.length > 0 && offset < page.total;
    });
    if (!signal.aborted) this.#read = { after: first, papers, reach };
  }

  /** Reads which papers have notes or highlights, until `signal` stops it. */
  async readNotes(signal: AbortSignal): Promise<void> {
    const keys = new Set<string>();
    let after: string | undefined;
    const reach = await this.#pages(signal, async () => {
      const page = await this.#store.listAnnotations(
        { limit: PAGE, ...(after ? { after } : {}) },
        signal,
      );
      for (const annotation of page.annotations) keys.add(paperKey(annotation));
      after = page.nextCursor ?? undefined;
      return after !== undefined;
    });
    if (!signal.aborted) this.#notes = { keys, reach };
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
