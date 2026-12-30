/**
 * What the page of a published site shows: the site, the page or the card open in
 * it, and what a search of it found. A read that a newer one replaced is dropped
 * when it comes back, so a slow answer never shows over a later one; a page's read is
 * stopped as well.
 */
import { pageTree, type PageTreeNode, type PlacedPage } from '$lib/logic/page-tree.ts';
import { isBackendError, isSignedOut } from '$lib/state/problems.ts';
import type {
  SiteHit,
  SitePage,
  SiteReader,
  SiteShell,
  SiteTarget,
} from '$lib/state/site-reader.ts';

import { PageSections } from './page-sections.svelte.ts';
import { searchWords } from './site-snippet.ts';

/** A page of a wiki's site, or a card of a board's, as its table of contents lists it. */
export interface SiteEntry extends PlacedPage {
  title: string;
  icon: string;
}

export type SiteStatus = 'loading' | 'ready' | 'missing' | 'failed';

/** The entries of the site's table of contents: a wiki's pages, or a board's cards. */
export function entriesOf(shell: SiteShell): SiteEntry[] {
  const listed = shell.containerKind === 'wiki' ? shell.pages : shell.cards;
  return listed.map(({ id, parentId, order, title, icon }) => ({
    id,
    parentId,
    order,
    title,
    icon,
  }));
}

/** Why a copy of a site was not made, for the text that says so. */
export type CloneFailure = 'signedOut' | 'signInAgain' | 'storageFull' | 'gone' | 'other';

/**
 * What a refused copy means to the reader: sign in; sign in again, as the workspace
 * asks (through its organization's provider, or with the password of an own space);
 * no room left; nothing to copy; or else.
 */
export function cloneFailureOf(error: unknown): CloneFailure {
  if (!isBackendError(error)) return 'other';
  if (error.status === 401) return isSignedOut(error) ? 'signedOut' : 'signInAgain';
  if (error.reason === 'storage_full') return 'storageFull';
  return error.status === 404 ? 'gone' : 'other';
}

/** The status a failed read leaves: an address that opens nothing, or a failure. */
function statusOf(error: unknown): SiteStatus {
  return isBackendError(error) && error.status === 404 ? 'missing' : 'failed';
}

export class SiteView {
  shell = $state.raw<SiteShell | undefined>(undefined);
  status = $state<SiteStatus>('loading');
  page = $state.raw<SitePage | undefined>(undefined);
  pageStatus = $state<SiteStatus>('loading');
  /** The sections of the page open, once it is drawn. */
  readonly sections = new PageSections();
  hits = $state.raw<SiteHit[]>([]);
  /** The words that `hits` were found by, whatever is typed since. */
  foundBy = $state.raw<readonly string[]>([]);
  searching = $state(false);
  /** Whether the last search failed (busy, too often, or no connection), not found nothing. */
  searchFailed = $state(false);
  /** The page picked from a search and the words it was found by, until it is opened at them. */
  sought = $state.raw<{ readonly id: string; readonly words: readonly string[] }>();

  /** Loads the reader's code; called again after a load that failed. */
  readonly #load: () => Promise<SiteReader>;
  #loading: Promise<SiteReader> | undefined;
  /** The reader once it is there: the addresses of the site's files are made by it. */
  #ready: SiteReader | undefined;
  #shellReads = 0;
  #pageReads = 0;
  /** The page last asked for: the one open, or on its way. */
  #asked: string | undefined;
  /** Stops the page read under way, once another page is asked or none is. */
  #pageRead: AbortController | undefined;
  #searches = 0;

  constructor(load: () => Promise<SiteReader>) {
    this.#load = load;
  }

  /** The reader, loaded once; a load that failed is tried again by the next read. */
  #reader(): Promise<SiteReader> {
    this.#loading ??= this.#load().then(
      (ready) => (this.#ready = ready),
      (error: unknown) => {
        this.#loading = undefined;
        throw error;
      },
    );
    return this.#loading;
  }

  /** The table of contents as a tree, a page above the pages below it. */
  tree: PageTreeNode<SiteEntry>[] = $derived(this.shell ? pageTree(entriesOf(this.shell)) : []);

  /** Reads the site at `slug` anew. */
  async open(slug: string): Promise<void> {
    const reading = ++this.#shellReads;
    this.status = 'loading';
    try {
      const shell = await (await this.#reader()).shell(slug);
      if (reading !== this.#shellReads) return;
      this.shell = shell;
      this.status = 'ready';
    } catch (error) {
      if (reading === this.#shellReads) this.status = statusOf(error);
    }
  }

  /** Reads the page or the card `pageId` of the site at `slug`. */
  async openPage(slug: string, pageId: string): Promise<void> {
    const reading = ++this.#pageReads;
    this.#asked = pageId;
    this.#pageRead?.abort();
    const read = (this.#pageRead = new AbortController());
    this.pageStatus = 'loading';
    // Another page's text is not shown at this page's address while it is read.
    if (this.page?.id !== pageId) this.page = undefined;
    if (this.sought?.id !== pageId) this.sought = undefined;
    try {
      const page = await (await this.#reader()).page(slug, pageId, read.signal);
      if (reading !== this.#pageReads) return;
      this.page = page;
      this.pageStatus = 'ready';
    } catch (error) {
      if (reading === this.#pageReads) {
        this.page = undefined;
        this.pageStatus = statusOf(error);
      }
    }
  }

  /** Forgets the page that was open: the site's first is shown, or none. */
  closePage(): void {
    this.#pageReads += 1;
    this.#asked = undefined;
    this.#pageRead?.abort();
    this.page = undefined;
    this.sought = undefined;
    this.pageStatus = 'ready';
  }

  /** Has the page `id` opened at the `words` it was found by, unless another was asked for since. */
  seek(id: string, words: readonly string[]): void {
    if (this.#asked === id) this.sought = { id, words };
  }

  /** Searches the site for `q`; an empty `q` finds nothing and asks nothing. */
  async search(slug: string, q: string): Promise<void> {
    const searching = ++this.#searches;
    this.searchFailed = false;
    if (q.trim() === '') {
      this.hits = [];
      this.searching = false;
      return;
    }
    this.searching = true;
    try {
      const hits = await (await this.#reader()).search(slug, q);
      if (searching !== this.#searches) return;
      this.hits = hits;
      this.foundBy = searchWords(q);
    } catch {
      if (searching === this.#searches) {
        this.hits = [];
        this.searchFailed = true;
      }
    } finally {
      if (searching === this.#searches) this.searching = false;
    }
  }

  /** The address of a file of the site at `slug`; none before the reader is there. */
  fileUrl(slug: string, fileId: string): string | undefined {
    return this.#ready?.fileUrl(slug, fileId);
  }

  /** The workspaces a copy of the site may go to; `undefined` for nobody signed in. */
  async targets(): Promise<SiteTarget[] | undefined> {
    return (await this.#reader()).targets();
  }

  /** Copies the site at `slug` into `workspaceId`; answers the copy's identifier. */
  async clone(slug: string, workspaceId: string): Promise<string> {
    return (await this.#reader()).clone(slug, workspaceId);
  }
}
