/**
 * The state of the catalog screen of one workspace: its catalogs, the page of entries
 * the filters ask for, and the recap. Each reading is given up when another is asked
 * for, and an answer that comes after a later one was asked for is dropped: the shown
 * entries are always those of the filters shown.
 */
import type {
  Catalog,
  CatalogEntry,
  CatalogEntryQuery,
  CatalogRecap,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';

import {
  appendPage,
  MAP_PAGE_SIZE,
  matchesQuery,
  READ_MOST,
  topTags,
  type TagCount,
} from './catalog.ts';

export type Loading = 'loading' | 'ready' | 'failed';

/**
 * Every entry of a query, or why there are none to give: a page could not be read (`failed`),
 * they are more than are read (`many`), or the reader went on to another query or screen (`left`).
 */
export type EveryEntry = readonly CatalogEntry[] | 'failed' | 'many' | 'left';

export class CatalogHub {
  readonly api: CatalogsApi;
  readonly workspaceId: string;

  catalogs = $state.raw<Catalog[]>([]);
  catalogsStatus = $state<Loading>('loading');
  entries = $state.raw<CatalogEntry[]>([]);
  entriesStatus = $state<Loading>('loading');
  /** Where the next page starts; none after the last. */
  next = $state<string | null>(null);
  loadingMore = $state(false);
  /** The last page after those shown could not be read; pressing again asks again. */
  moreFailed = $state(false);
  /**
   * The tags most of the entries read have, to narrow them by. One chosen, the entries are its
   * own: the others stay as they were, to choose from and in their places.
   */
  topTags = $state.raw<readonly TagCount[]>([]);
  recap = $state.raw<CatalogRecap | undefined>(undefined);
  recapStatus = $state<Loading>('loading');

  #catalogsTurn = 0;
  #entriesTurn = 0;
  #recapTurn = 0;
  #asked: CatalogEntryQuery = {};
  /** The catalog the tags are of (`undefined` for all of them); null while they are of none yet. */
  #taggedIn: string | undefined | null = null;
  /** The next page on its way, and every page: who asks meanwhile waits for the same. */
  #more: Promise<void> | undefined;
  #all: Promise<EveryEntry> | undefined;
  #catalogsStop: AbortController | undefined;
  #entriesStop: AbortController | undefined;
  #recapStop: AbortController | undefined;

  constructor(api: CatalogsApi, workspaceId: string) {
    this.api = api;
    this.workspaceId = workspaceId;
  }

  async loadCatalogs(): Promise<void> {
    this.#catalogsStop?.abort();
    const stop = new AbortController();
    this.#catalogsStop = stop;
    const turn = ++this.#catalogsTurn;
    this.catalogsStatus = 'loading';
    try {
      const catalogs = await this.api.listCatalogs(this.workspaceId, stop.signal);
      if (turn !== this.#catalogsTurn) return;
      this.catalogs = catalogs;
      this.catalogsStatus = 'ready';
    } catch {
      if (turn !== this.#catalogsTurn) return;
      this.catalogsStatus = 'failed';
    }
  }

  /** Reads the first page of what `query` asks for, in place of what is shown. */
  async loadEntries(query: CatalogEntryQuery): Promise<void> {
    this.#entriesStop?.abort();
    const stop = new AbortController();
    this.#entriesStop = stop;
    const turn = ++this.#entriesTurn;
    this.#asked = query;
    this.entriesStatus = 'loading';
    this.loadingMore = false;
    this.moreFailed = false;
    this.#more = undefined;
    this.#all = undefined;
    try {
      const page = await this.api.listEntries(this.workspaceId, query, stop.signal);
      if (turn !== this.#entriesTurn) return;
      this.entries = page.entries;
      this.next = page.nextCursor;
      this.#offerTags();
      this.entriesStatus = 'ready';
    } catch {
      if (turn !== this.#entriesTurn) return;
      this.entriesStatus = 'failed';
    }
  }

  /** Reads the page after those shown, for the same query: `limit` entries, or as many as the first. */
  async loadMore(limit = this.#asked.limit): Promise<void> {
    if (this.next === null) return;
    const reading = (this.#more ??= this.#readNext(this.next, limit));
    await reading;
    if (this.#more === reading) this.#more = undefined;
  }

  /** Whether there are more entries than are read to sort them or to take them out. */
  get tooMany(): boolean {
    return this.next !== null && this.entries.length >= READ_MOST;
  }

  /** Every entry of the query shown, the pages not read yet read first. */
  async readAll(): Promise<EveryEntry> {
    if (this.entriesStatus !== 'ready') return 'left';
    const reading = (this.#all ??= this.#readRest());
    const all = await reading;
    if (this.#all === reading) this.#all = undefined;
    return all;
  }

  async #readRest(): Promise<EveryEntry> {
    const turn = this.#entriesTurn;
    while (this.next !== null) {
      if (this.tooMany) return 'many';
      await this.loadMore(MAP_PAGE_SIZE);
      if (turn !== this.#entriesTurn) return 'left';
      if (this.moreFailed) return 'failed';
    }
    return this.entries;
  }

  async #readNext(cursor: string, limit: number | undefined): Promise<void> {
    const turn = this.#entriesTurn;
    const signal = this.#entriesStop?.signal;
    this.loadingMore = true;
    this.moreFailed = false;
    try {
      const query = { ...this.#asked, cursor, ...(limit === undefined ? {} : { limit }) };
      const page = await this.api.listEntries(this.workspaceId, query, signal);
      if (turn !== this.#entriesTurn) return;
      this.entries = appendPage(this.entries, page.entries);
      this.next = page.nextCursor;
      this.#offerTags();
    } catch {
      if (turn === this.#entriesTurn) this.moreFailed = true;
    } finally {
      if (turn === this.#entriesTurn) this.loadingMore = false;
    }
  }

  #offerTags(): void {
    const { catalogId, tag } = this.#asked;
    if (tag !== undefined && catalogId === this.#taggedIn) return;
    this.#taggedIn = catalogId;
    this.topTags = topTags(this.entries);
  }

  async loadRecap(catalogId: string | undefined, year: number | undefined): Promise<void> {
    this.#recapStop?.abort();
    const stop = new AbortController();
    this.#recapStop = stop;
    const turn = ++this.#recapTurn;
    this.recapStatus = 'loading';
    try {
      const recap = await this.api.recap(this.workspaceId, catalogId, year, stop.signal);
      if (turn !== this.#recapTurn) return;
      this.recap = recap;
      this.recapStatus = 'ready';
    } catch {
      if (turn !== this.#recapTurn) return;
      this.recapStatus = 'failed';
    }
  }

  /** Puts a recorded or changed entry where the list shows it if it matches the active query. */
  showEntry(entry: CatalogEntry): void {
    if (!matchesQuery(entry, this.#asked)) {
      this.entries = this.entries.filter((one) => one.id !== entry.id);
      return;
    }
    const shown = this.entries.some((one) => one.id === entry.id);
    this.entries = shown
      ? this.entries.map((one) => (one.id === entry.id ? entry : one))
      : [entry, ...this.entries];
  }

  forgetEntry(entryId: string): void {
    this.entries = this.entries.filter((shown) => shown.id !== entryId);
  }

  catalogOf(catalogId: string): Catalog | undefined {
    return this.catalogs.find((catalog) => catalog.id === catalogId);
  }

  /** Gives up every reading under way: the screen is going. */
  stop(): void {
    this.#catalogsTurn += 1;
    this.#entriesTurn += 1;
    this.#recapTurn += 1;
    this.#catalogsStop?.abort();
    this.#entriesStop?.abort();
    this.#recapStop?.abort();
  }
}
