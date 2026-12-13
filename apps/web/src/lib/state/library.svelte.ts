/**
 * Reactive store for the workspace Paper RAG Library screen (`LibraryScreen`),
 * guarding every async list, search, detail, and page-reader fetch with
 * monotonic sequence counters and `AbortController` cancellation so stale
 * responses from earlier tabs, queries, or workspaces are always discarded.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import type {
  BibliographyFormat,
  CreateCitationRequest,
  ImportBibliographyResponse,
  IngestIdentifierResponse,
  LibraryAnnotationsPage,
  LibraryApi,
  LibraryItemDetailView,
  LibraryItemView,
  ListLibraryAnnotationsQuery,
  PaperBacklinkView,
  PaperCitationView,
  PaperPagesResponse,
  PaperScope,
  PaperSearchHit,
  PaperVisibilityKind,
  PieceKind,
  RekeyedItem,
  SimilarPapers,
} from './library-types.ts';
import { problemLine } from './problem-line.ts';
import { isBackendError } from './problems.ts';

export type SelectedPaperRef =
  | {
      readonly kind: 'item';
      readonly ownerId: string;
      readonly libraryId: string;
      readonly itemKey: string;
      readonly davNodeId?: string | null | undefined;
    }
  | {
      readonly kind: 'file';
      readonly davNodeId: string;
      readonly title: string;
      readonly pieceKind?: PieceKind | null | undefined;
    };

/** Indexed pages read at a time (`GET /library/pages`). */
export const PAGE_WINDOW = 5;

/**
 * Where the window of pages after the one from `from` starts. The server cuts a window at
 * its 32 KiB budget (`truncated`), often within its last page, as Korean text fills it
 * fast: the next window starts at that page, which then has the budget to itself, or
 * after it when it was the only page shown. A whole window on would skip the pages past
 * the cut for good.
 */
export function nextPageFrom(
  from: number,
  read: Pick<PaperPagesResponse, 'pages' | 'truncated'>,
): number {
  const last = read.pages.at(-1)?.pageNumber;
  if (!read.truncated || last === undefined) return from + PAGE_WINDOW;
  return last > from ? last : last + 1;
}

export class LibraryStore {
  readonly workspaceId: string;
  readonly #loadApi: () => Promise<LibraryApi>;

  scope = $state<PaperScope>('all');
  query = $state('');
  items = $state.raw<LibraryItemView[]>([]);
  total = $state(0);
  listStatus = $state<'loading' | 'ready' | 'failed'>('loading');
  listError = $state('');

  hits = $state.raw<PaperSearchHit[]>([]);
  searchStatus = $state<'idle' | 'loading' | 'ready' | 'failed'>('idle');
  searchError = $state('');
  queryCut = $state(false);

  selected = $state.raw<SelectedPaperRef | undefined>(undefined);
  detail = $state.raw<LibraryItemDetailView | undefined>(undefined);
  fileBacklinks = $state.raw<PaperBacklinkView[]>([]);
  detailStatus = $state<'idle' | 'loading' | 'ready' | 'failed'>('idle');

  pages = $state.raw<PaperPagesResponse | undefined>(undefined);
  pageFrom = $state(1);
  /** Where the next window of pages starts ({@link nextPageFrom}). */
  get nextPageFrom(): number {
    return this.pages ? nextPageFrom(this.pageFrom, this.pages) : this.pageFrom + PAGE_WINDOW;
  }
  pagesStatus = $state<'idle' | 'loading' | 'ready' | 'failed'>('idle');
  pagesError = $state('');

  busy = $state(false);
  actionError = $state('');
  /** The items the last share gave a new citation key, theirs being taken in the workspace. */
  rekeyed = $state.raw<readonly RekeyedItem[]>([]);

  #listSeq = 0;
  #listAbort: AbortController | undefined;
  #searchSeq = 0;
  #searchAbort: AbortController | undefined;
  #detailSeq = 0;
  #detailAbort: AbortController | undefined;
  #pagesSeq = 0;
  #pagesAbort: AbortController | undefined;
  #disposed = false;

  constructor(workspaceId: string, loadApi: () => Promise<LibraryApi>) {
    this.workspaceId = workspaceId;
    this.#loadApi = loadApi;
  }

  dispose(): void {
    this.#disposed = true;
    this.#listAbort?.abort();
    this.#searchAbort?.abort();
    this.#detailAbort?.abort();
    this.#pagesAbort?.abort();
  }

  #isDisposed(): boolean {
    return this.#disposed;
  }

  async loadList(scope: PaperScope = this.scope): Promise<void> {
    this.scope = scope;
    const seq = ++this.#listSeq;
    this.#listAbort?.abort();
    const stop = new AbortController();
    this.#listAbort = stop;
    this.listStatus = 'loading';
    this.listError = '';
    try {
      const api = await this.#loadApi();
      const res = await api.listItems(this.workspaceId, { scope, limit: 100 }, stop.signal);
      if (this.#disposed || seq !== this.#listSeq) return;
      this.items = res.items;
      this.total = res.total;
      this.listStatus = 'ready';
    } catch (error: unknown) {
      if (this.#disposed || seq !== this.#listSeq || stop.signal.aborted) return;
      this.listStatus = 'failed';
      this.listError = describeError(error);
    }
  }

  async runSearch(rawQuery: string = this.query): Promise<void> {
    this.query = rawQuery;
    const trimmed = rawQuery.trim();
    const seq = ++this.#searchSeq;
    this.#searchAbort?.abort();
    if (trimmed === '') {
      this.hits = [];
      this.queryCut = false;
      this.searchStatus = 'idle';
      this.searchError = '';
      return;
    }
    const stop = new AbortController();
    this.#searchAbort = stop;
    this.searchStatus = 'loading';
    this.searchError = '';
    try {
      const api = await this.#loadApi();
      const res = await api.searchPapers(
        this.workspaceId,
        { q: trimmed, scope: this.scope, limit: 30 },
        stop.signal,
      );
      if (this.#disposed || seq !== this.#searchSeq) return;
      this.hits = res.hits;
      this.queryCut = res.queryCut;
      this.searchStatus = 'ready';
    } catch (error: unknown) {
      if (this.#disposed || seq !== this.#searchSeq || stop.signal.aborted) return;
      this.searchStatus = 'failed';
      this.searchError = describeError(error);
    }
  }

  async selectItem(item: LibraryItemView, initialPage = 1): Promise<void> {
    const ref: SelectedPaperRef = {
      kind: 'item',
      ownerId: item.ownerId,
      libraryId: item.libraryId,
      itemKey: item.itemKey,
      davNodeId: item.davNodeId,
    };
    await this.openSelection(ref, initialPage);
  }

  async selectHit(hit: PaperSearchHit): Promise<void> {
    const page = hit.pageNumber && hit.pageNumber > 0 ? hit.pageNumber : 1;
    if (hit.itemKey && hit.ownerId && hit.libraryId) {
      await this.openSelection(
        {
          kind: 'item',
          ownerId: hit.ownerId,
          libraryId: hit.libraryId,
          itemKey: hit.itemKey,
          davNodeId: hit.davNodeId,
        },
        page,
      );
      return;
    }
    if (hit.davNodeId) {
      const { davNodeId, title, pieceKind } = hit;
      await this.openSelection({ kind: 'file', davNodeId, title, pieceKind }, page);
    }
  }

  /** The papers likest `ref`, by the vectors already made of their pages. */
  async similarTo(ref: SelectedPaperRef, signal: AbortSignal): Promise<SimilarPapers> {
    const api = await this.#loadApi();
    const asked =
      ref.kind === 'item'
        ? { ownerId: ref.ownerId, libraryId: ref.libraryId, itemKey: ref.itemKey }
        : { davNodeId: ref.davNodeId };
    return api.similarPapers(this.workspaceId, asked, signal);
  }

  async openSelection(ref: SelectedPaperRef, initialPage = 1): Promise<void> {
    this.selected = ref;
    this.actionError = '';
    const seq = ++this.#detailSeq;
    this.#detailAbort?.abort();
    const stop = new AbortController();
    this.#detailAbort = stop;
    this.#pagesAbort?.abort();
    this.#pagesAbort = undefined;
    ++this.#pagesSeq;
    this.detailStatus = 'loading';
    this.detail = undefined;
    this.fileBacklinks = [];
    this.pages = undefined;
    this.pagesStatus = 'idle';
    this.pagesError = '';
    try {
      const api = await this.#loadApi();
      if (ref.kind === 'item') {
        const res = await api.getItemDetail(
          this.workspaceId,
          ref.itemKey,
          { ownerId: ref.ownerId, libraryId: ref.libraryId },
          stop.signal,
        );
        if (this.#disposed || seq !== this.#detailSeq) return;
        this.detail = res;
        this.detailStatus = 'ready';
        if (res.item.canOpenFile && res.item.pageCount > 0) {
          void this.loadPages(initialPage);
        }
      } else {
        const res = await api.listBacklinks(
          this.workspaceId,
          { davNodeId: ref.davNodeId },
          stop.signal,
        );
        if (this.#disposed || seq !== this.#detailSeq) return;
        this.fileBacklinks = res.backlinks;
        this.detailStatus = 'ready';
        void this.loadPages(initialPage);
      }
    } catch (error: unknown) {
      if (this.#disposed || seq !== this.#detailSeq || stop.signal.aborted) return;
      this.detailStatus = 'failed';
      this.actionError = describeError(error);
    }
  }

  async loadPages(fromPage: number): Promise<void> {
    const sel = this.selected;
    if (!sel) return;
    const start = Math.max(1, Math.trunc(fromPage));
    this.pageFrom = start;
    const seq = ++this.#pagesSeq;
    this.#pagesAbort?.abort();
    const stop = new AbortController();
    this.#pagesAbort = stop;
    this.pagesStatus = 'loading';
    this.pagesError = '';
    try {
      const api = await this.#loadApi();
      const query =
        sel.kind === 'item'
          ? {
              ownerId: sel.ownerId,
              libraryId: sel.libraryId,
              itemKey: sel.itemKey,
              fromPage: start,
              toPage: start + PAGE_WINDOW - 1,
            }
          : { davNodeId: sel.davNodeId, fromPage: start, toPage: start + PAGE_WINDOW - 1 };
      const res = await api.readPages(this.workspaceId, query, stop.signal);
      if (this.#disposed || seq !== this.#pagesSeq) return;
      this.pages = res;
      this.pagesStatus = 'ready';
    } catch (error: unknown) {
      if (this.#disposed || seq !== this.#pagesSeq || stop.signal.aborted) return;
      this.pagesStatus = 'failed';
      this.pagesError = describeError(error);
    }
  }

  async setVisibility(item: LibraryItemView, visibility: PaperVisibilityKind): Promise<boolean> {
    if (this.#isDisposed()) return false;
    this.busy = true;
    this.actionError = '';
    this.rekeyed = [];
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return false;
      const answer = await api.batchUpdateVisibility(this.workspaceId, {
        items: [{ libraryId: item.libraryId, itemKey: item.itemKey }],
        visibility,
      });
      if (this.#isDisposed()) return false;
      this.rekeyed = answer.rekeyed;
      await this.refreshCurrent();
      return !this.#isDisposed();
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = describeError(error);
      return false;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async ingestIdentifier(
    identifier: string,
    visibility: PaperVisibilityKind = 'owner',
  ): Promise<IngestIdentifierResponse | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.actionError = '';
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return undefined;
      const res = await api.ingestIdentifier(this.workspaceId, { identifier, visibility });
      if (this.#isDisposed()) return undefined;
      await this.loadList(this.scope);
      if (this.#isDisposed()) return undefined;
      await this.selectItem(res.item);
      return this.#isDisposed() ? undefined : res;
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = ingestProblem(error);
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async importBibliography(
    content: string,
    format?: BibliographyFormat,
  ): Promise<ImportBibliographyResponse | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.actionError = '';
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return undefined;
      const res = await api.importBibliography(this.workspaceId, content, format);
      if (this.#isDisposed()) return undefined;
      await this.loadList(this.scope);
      return this.#isDisposed() ? undefined : res;
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = describeError(error);
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async citeToCard(
    cardId: string,
    request: CreateCitationRequest,
  ): Promise<PaperCitationView | undefined> {
    if (this.#isDisposed()) return undefined;
    this.busy = true;
    this.actionError = '';
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return undefined;
      const created = await api.createCardCitation(this.workspaceId, cardId, request);
      if (this.#isDisposed()) return undefined;
      await this.refreshCurrent();
      return this.#isDisposed() ? undefined : created;
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = describeError(error);
      return undefined;
    } finally {
      if (!this.#isDisposed()) this.busy = false;
    }
  }

  async downloadSelectedFile(): Promise<void> {
    if (this.#isDisposed()) return;
    const davNodeId =
      this.selected?.kind === 'file' ? this.selected.davNodeId : this.detail?.item.davNodeId;
    if (!davNodeId) return;
    this.actionError = '';
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return;
      const file = await api.downloadFile(this.workspaceId, davNodeId);
      if (this.#isDisposed()) return;
      triggerBlobDownload(file.bytes, file.name);
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = describeError(error);
    }
  }

  /** Downloads the reader's items of the scope shown, or `item` alone, as `format`. */
  async exportBibliography(format: BibliographyFormat, item?: LibraryItemView): Promise<void> {
    if (this.#isDisposed()) return;
    this.actionError = '';
    const query = item
      ? { format, itemKey: item.itemKey, ownerId: item.ownerId, libraryId: item.libraryId }
      : { format, scope: this.scope };
    try {
      const api = await this.#loadApi();
      if (this.#isDisposed()) return;
      const file = await api.exportBibliography(this.workspaceId, query);
      if (this.#isDisposed()) return;
      triggerBlobDownload(file.bytes, file.name);
    } catch (error: unknown) {
      if (!this.#isDisposed()) this.actionError = describeError(error);
    }
  }

  async listAnnotations(
    query: ListLibraryAnnotationsQuery,
    signal?: AbortSignal,
  ): Promise<LibraryAnnotationsPage> {
    const api = await this.#loadApi();
    if (!api.listAnnotations) return { annotations: [], nextCursor: null };
    return api.listAnnotations(this.workspaceId, query, signal);
  }

  async refreshCurrent(): Promise<void> {
    if (this.#isDisposed()) return;
    await this.loadList(this.scope);
    if (this.#isDisposed()) return;
    if (this.query.trim() !== '') await this.runSearch(this.query);
    if (this.#isDisposed()) return;
    if (this.selected) await this.openSelection(this.selected, this.pageFrom);
  }
}

export function triggerBlobDownload(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.style.display = 'none';
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, 10_000);
}

/** What a failed request of the library says to its reader (`problem-line.ts`). */
export function describeError(error: unknown): string {
  return problemLine(error, m.library_action_failed);
}

/**
 * What a failed ingest of a DOI or arXiv ID says: the paper is kept in another workspace
 * (409), or no paper was found for the identifier (400): neither passes on a retry.
 */
function ingestProblem(error: unknown): string {
  if (isBackendError(error) && error.status === 409) return m.library_paper_elsewhere();
  if (isBackendError(error) && error.status === 400) return m.library_check_identifier();
  return describeError(error);
}
