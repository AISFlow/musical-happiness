/**
 * The papers the library's screen lists: those the store read (`LibraryStore.items`, the
 * first hundred), narrowed and ordered as the reader chose. A choice is of the whole
 * library, so the rest of it is read when one is made, and what has notes when that is
 * asked: neither before. The screen runs the two readings (`restAfter`, `needsNotes`)
 * and stops them with a signal.
 */
import type {
  LibraryAnnotation,
  LibraryApi,
  LibraryItemView,
  PaperScope,
} from '$lib/state/library-types.ts';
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
import { PaperSelection } from './paper-selection.svelte.ts';

/** The most papers, and the most annotations, one request gives. */
const PAGE = 200;
/** How often a list that changes while it is read is read again from its start. */
const RESTARTS_MAX = 3;
/** The most requests of one reading from its start: ten thousand papers, or annotations. */
const PAGES_MAX = 50;
/** How many papers are listed at a time. */
const ROWS = 100;

/**
 * How far a reading came: to the end, to {@link PAGES_MAX}, to a request that failed, or to
 * one that found the list changed since the one before.
 */
type Reach = 'end' | 'bound' | 'failed' | 'moved';

interface Pass {
  readonly papers: readonly LibraryItemView[];
  /** How many papers the server counted, as of the last request. */
  readonly total: number;
  readonly reach: Reach;
}

interface Whole extends Pass {
  /** The store's papers when these were read: once it reads its list again, these are out of date. */
  readonly after: readonly LibraryItemView[];
}

interface Notes {
  /** The store's papers when these were read: once it reads its list again, these are out of date. */
  readonly after: readonly LibraryItemView[];
  readonly keys: ReadonlySet<string>;
  readonly reach: Reach;
}

export class LibraryPapers {
  readonly #store: LibraryStore;
  readonly #loadApi: () => Promise<LibraryApi>;
  readonly #locale: () => string;
  /** The papers chosen to be compared. */
  readonly selection = new PaperSelection();

  #filter = $state.raw<PaperFilter>(NO_FILTER);
  #sort = $state<PaperSort>('updated');
  #most = $state(ROWS);
  /** The reader went on past the papers the store read. */
  #wentOn = $state(false);
  #read = $state.raw<Whole | undefined>(undefined);
  #notes = $state.raw<Notes | undefined>(undefined);
  #allExportFailed = false;

  readonly #rest = $derived.by(() =>
    this.#read?.after === this.#store.items ? this.#read : undefined,
  );
  readonly #notesForList = $derived.by(() =>
    this.#notes?.after === this.#store.items ? this.#notes : undefined,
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
      this.#notesForList?.keys ?? keysOf([]),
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
  readonly needsNotes = $derived.by(() => this.#filter.notes && !this.#notesForList);
  /** The papers whose notes are to be read; undefined when they need not be. */
  readonly notesAfter = $derived.by(() => (this.needsNotes ? this.#store.items : undefined));

  constructor(store: LibraryStore, loadApi: () => Promise<LibraryApi>, locale: () => string) {
    this.#store = store;
    this.#loadApi = loadApi;
    this.#locale = locale;
  }

  /** The papers read, whatever is chosen of them. */
  get all(): readonly LibraryItemView[] {
    return this.#papers;
  }

  get filter(): PaperFilter {
    return this.#filter;
  }

  get sort(): PaperSort {
    return this.#sort;
  }

  /** How many papers there are, as of the last reading. */
  get total(): number {
    return this.#rest?.total ?? this.#store.total;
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
    return (
      this.#filter.notes && this.#notesForList !== undefined && this.#notesForList.reach !== 'end'
    );
  }

  /** Whether papers may be missing from {@link listed}: no file is made of a part. */
  get cut(): boolean {
    return this.cutAt !== undefined || this.notesCut;
  }

  /** Whether they are missing for a request that failed, which can be tried again. */
  get failed(): boolean {
    return (
      this.#rest?.reach === 'failed' || (this.notesCut && this.#notesForList?.reach === 'failed')
    );
  }

  /** Whether the last workspace-wide export read could not finish. */
  get allExportFailed(): boolean {
    return this.#allExportFailed;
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
    if (this.#notesForList?.reach === 'failed') this.#notes = undefined;
  }

  /**
   * Reads what {@link listed} needs and was not read, the notes too where they were chosen
   * meanwhile. False when papers may still be missing: a reading failed or stopped at its
   * bound, or the list was left for another.
   */
  async readWhole(signal: AbortSignal): Promise<boolean> {
    const { items } = this.#store;
    if (this.#unread) await this.readRest(items, signal);
    if (this.needsNotes) await this.readNotes(signal);
    return !signal.aborted && items === this.#store.items && !this.cut && !this.needsNotes;
  }

  /**
   * All papers visible in the workspace so a `.bib` file assigns keys as the whole
   * workspace does. Undefined where either the current list or the workspace could not be
   * read whole, or the list was left for another.
   */
  async allForExport(signal: AbortSignal): Promise<readonly LibraryItemView[] | undefined> {
    this.#allExportFailed = false;
    if (!(await this.readWhole(signal))) return undefined;
    if (this.#store.scope === 'all') return this.#papers;
    if (this.listed.length === 0) return [];
    const { items } = this.#store;
    const pass = await this.#readScope('all', signal);
    if (signal.aborted || items !== this.#store.items) return undefined;
    if (pass.reach !== 'end') {
      this.#allExportFailed = true;
      return undefined;
    }
    if (this.needsNotes && !(await this.readWhole(signal))) return undefined;
    return pass.papers;
  }

  /**
   * Reads all of the library until `signal` stops it: from its start, as `first`, the
   * papers the store read, may be of long ago. A list that changes under the reading is
   * read again from its start, and is said to have failed when it never holds still.
   */
  async readRest(first: readonly LibraryItemView[], signal: AbortSignal): Promise<void> {
    const pass = await this.#readScope(this.#store.scope, signal);
    if (signal.aborted) return;
    const reach = pass.reach === 'moved' ? 'failed' : pass.reach;
    // Of a reading that ended early the store's papers may be more.
    const papers = reach === 'end' || pass.papers.length > first.length ? pass.papers : first;
    this.#read = { after: first, papers, total: Math.max(pass.total, papers.length), reach };
  }

  async #readScope(scope: PaperScope, signal: AbortSignal): Promise<Pass> {
    let pass = await this.#pass(scope, signal);
    for (let restarts = 0; pass.reach === 'moved' && restarts < RESTARTS_MAX; restarts += 1) {
      pass = await this.#pass(scope, signal);
    }
    return pass;
  }

  /**
   * Reads the papers of `scope` once from their start. The server gives papers by place, so each page
   * starts at the last paper read: where that is no longer there, or there are not as many
   * papers as the server counts, the list has moved.
   */
  async #pass(scope: PaperScope, signal: AbortSignal): Promise<Pass> {
    let papers: readonly LibraryItemView[] = [];
    let { total } = this.#store;
    const reach = await this.#pages(signal, async (api) => {
      const offset = Math.max(papers.length - 1, 0);
      const page = await api.listItems(
        this.#store.workspaceId,
        { scope, limit: PAGE, offset },
        signal,
      );
      ({ total } = page);
      const longer = joined(papers, page.items);
      const isStuck = longer?.length === papers.length && papers.length < total;
      if (!longer || isStuck || longer.length > total) return 'moved';
      papers = longer;
      return papers.length < total ? 'more' : 'end';
    });
    return { papers, total, reach };
  }

  /** Reads which papers have notes or highlights, until `signal` stops it. */
  async readNotes(signal: AbortSignal): Promise<void> {
    const after = this.#store.items;
    const annotations: LibraryAnnotation[] = [];
    let cursor: string | undefined;
    const reach = await this.#pages(signal, async () => {
      const page = await this.#store.listAnnotations(
        { limit: PAGE, ...(cursor ? { after: cursor } : {}) },
        signal,
      );
      annotations.push(...page.annotations);
      cursor = page.nextCursor ?? undefined;
      return cursor === undefined ? 'end' : 'more';
    });
    if (!signal.aborted && after === this.#store.items) {
      this.#notes = { after, keys: keysOf(annotations), reach };
    }
  }

  /** Runs `next` page after page while there is more, {@link PAGES_MAX} at most; a failure is told. */
  async #pages(
    signal: AbortSignal,
    next: (api: LibraryApi) => Promise<Reach | 'more'>,
  ): Promise<Reach> {
    try {
      const api = await this.#loadApi();
      for (let page = 0; page < PAGES_MAX && !signal.aborted; page += 1) {
        const step = await next(api);
        if (step !== 'more') return step;
      }
      return 'bound';
    } catch {
      return 'failed';
    }
  }
}
