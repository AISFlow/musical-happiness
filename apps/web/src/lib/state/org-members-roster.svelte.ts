/**
 * Cursor-paged, searchable member roster state for `OrgAdmin`.
 * Keeps loaded pages, nextCursor, and error-retry semantics tied strictly to the
 * last succeeded query (`loadedQuery`), and preserves loaded depth across full reloads.
 */
import { isSignedOut } from './backend.ts';
import type { Organizations, OrgMember, OrgMembersPage, OrgMembersQuery } from './organization.ts';

export class OrgMembersRoster {
  readonly #api: Organizations;
  readonly #orgId: string;
  readonly #onSignedOut: ((error: unknown) => void) | undefined;

  members = $state.raw<OrgMember[]>([]);
  nextCursor = $state<string | null>(null);
  query = $state('');
  loadedQuery = $state('');
  searching = $state(false);
  loadingMore = $state(false);
  readonly loading = $derived(this.searching || this.loadingMore);
  error = $state(false);
  errorKind = $state<'replace' | 'append' | null>(null);
  revision = $state(0);

  #seq = 0;
  #loadedMore = false;
  #removedPending = false;
  #unfilteredCount: number | undefined = undefined;

  constructor(api: Organizations, orgId: string, onSignedOut?: (error: unknown) => void) {
    this.#api = api;
    this.#orgId = orgId;
    this.#onSignedOut = onSignedOut;
  }

  /** Marks a member removal so the next full reload bumps `revision` once. */
  noteRemoved(): void {
    this.#removedPending = true;
  }

  /** Starts a full-load member fetch, preserving loaded depth if the user paged further. */
  beginFullLoad(): { seq: number; q: string; request: OrgMembersQuery | undefined } {
    const seq = ++this.#seq;
    const q = this.query.trim();
    const preservedPerPage =
      this.#loadedMore && q === this.loadedQuery && this.members.length > 0
        ? Math.min(1000, this.members.length)
        : undefined;
    const request: OrgMembersQuery | undefined =
      q || preservedPerPage !== undefined
        ? {
            ...(q ? { q } : {}),
            ...(preservedPerPage !== undefined ? { perPage: preservedPerPage } : {}),
          }
        : undefined;
    this.searching = true;
    this.loadingMore = false;
    return { seq, q, request };
  }

  /** Applies the member page from a full `OrgAdmin.load()` if it is still current. */
  applyFullLoad(seq: number, q: string, page: OrgMembersPage): void {
    if (seq !== this.#seq) return;
    const prevCount = this.#unfilteredCount;
    if (!q) this.#unfilteredCount = page.members.length;
    const countChanged = !q && prevCount !== undefined && page.members.length !== prevCount;
    this.members = page.members;
    this.nextCursor = page.nextCursor;
    this.loadedQuery = q;
    this.error = false;
    this.errorKind = null;
    if (this.#removedPending || countChanged) {
      this.#removedPending = false;
      this.revision += 1;
    }
  }

  /** Clears loading flags for a finished or failed full `OrgAdmin.load()`. */
  finishFullLoad(seq: number): void {
    if (seq !== this.#seq) return;
    this.searching = false;
    this.loadingMore = false;
  }

  async #read(append: boolean, trimmedQuery: string, request?: OrgMembersQuery): Promise<void> {
    const seq = ++this.#seq;
    this.searching = !append;
    this.loadingMore = append;
    this.error = false;
    this.errorKind = null;
    try {
      const page = await this.#api.members(this.#orgId, request);
      if (seq !== this.#seq) return;
      if (append) {
        const seen: Record<string, true> = Object.create(null) as Record<string, true>;
        for (const existing of this.members) seen[existing.userId] = true;
        this.members = [...this.members, ...page.members.filter((m) => !seen[m.userId])];
        this.#loadedMore = true;
      } else {
        this.members = page.members;
        this.#loadedMore = false;
      }
      this.nextCursor = page.nextCursor;
      this.loadedQuery = trimmedQuery;
    } catch (error) {
      if (seq !== this.#seq) return;
      this.error = true;
      this.errorKind = append ? 'append' : 'replace';
      if (isSignedOut(error)) this.#onSignedOut?.(error);
    } finally {
      if (seq === this.#seq) {
        this.searching = false;
        this.loadingMore = false;
      }
    }
  }

  search(query: string): Promise<void> {
    this.query = query;
    const q = query.trim();
    if (q !== this.loadedQuery) {
      this.nextCursor = null;
      this.#loadedMore = false;
    }
    return this.#read(false, q, q ? { q } : undefined);
  }

  loadMore(): Promise<void> {
    const cursor = this.nextCursor;
    const q = this.query.trim();
    if (!cursor || this.loading || q !== this.loadedQuery || this.errorKind === 'replace') {
      return Promise.resolve();
    }
    return this.#read(true, q, { cursor, ...(q ? { q } : {}) });
  }

  retry(): Promise<void> {
    if (
      this.errorKind === 'append' &&
      this.nextCursor !== null &&
      this.query.trim() === this.loadedQuery
    ) {
      return this.loadMore();
    }
    return this.search(this.query);
  }
}
