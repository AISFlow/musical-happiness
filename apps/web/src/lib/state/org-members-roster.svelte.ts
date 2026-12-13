/**
 * Cursor-paged, searchable member roster state for `OrgAdmin`.
 * Keeps loaded pages, nextCursor, and error-retry semantics tied strictly to the
 * last succeeded query (`loadedQuery`), and preserves loaded depth across full reloads.
 */
import { untrack } from 'svelte';

import { isSignedOut, ssoOrgOf } from './backend.ts';
import type { Organizations, OrgMember, OrgMembersPage, OrgMembersQuery } from './organization.ts';

const MAX_PER_PAGE = 1000;

export interface OrgMembersRosterHooks {
  onSignedOut?: (error: unknown) => void;
  onSso?: () => void;
}

export interface FullMemberLoad {
  seq: number;
  q: string;
  targetDepth: number;
}

export class OrgMembersRoster {
  readonly #api: Organizations;
  readonly #orgId: string;
  readonly #hooks: OrgMembersRosterHooks | undefined;

  members = $state.raw<OrgMember[]>([]);
  nextCursor = $state<string | null>(null);
  query = $state('');
  loadedQuery = $state('');
  searching = $state(false);
  loadingMore = $state(false);
  readonly loading = $derived(this.searching || this.loadingMore);
  error = $state(false);
  errorKind = $state<'replace' | 'append' | null>(null);

  #seq = 0;
  #loadedMore = false;

  constructor(api: Organizations, orgId: string, hooks?: OrgMembersRosterHooks) {
    this.#api = api;
    this.#orgId = orgId;
    this.#hooks = hooks;
  }

  /** Starts a full-load member fetch without subscribing caller `$effect`s to roster state. */
  beginFullLoad(): FullMemberLoad {
    const seq = ++this.#seq;
    const { q, targetDepth } = untrack(() => {
      const trimmed = this.query.trim();
      const depth =
        this.#loadedMore && trimmed === this.loadedQuery && this.members.length > 0
          ? this.members.length
          : 0;
      return { q: trimmed, targetDepth: depth };
    });
    this.searching = true;
    this.loadingMore = false;
    return { seq, q, targetDepth };
  }

  /**
   * Fetches members for a full `OrgAdmin.load()`, keeping every request within `MAX_PER_PAGE`
   * and following `nextCursor` pages when prior loaded depth exceeds one page.
   */
  async fetchFullLoad(load: FullMemberLoad): Promise<OrgMembersPage | undefined> {
    try {
      const firstPerPage =
        load.targetDepth > 0 ? Math.min(MAX_PER_PAGE, load.targetDepth) : undefined;
      const firstRequest: OrgMembersQuery | undefined =
        load.q || firstPerPage !== undefined
          ? {
              ...(load.q ? { q: load.q } : {}),
              ...(firstPerPage !== undefined ? { perPage: firstPerPage } : {}),
            }
          : undefined;
      const firstPage = await this.#api.members(this.#orgId, firstRequest);
      if (load.seq !== this.#seq) return undefined;
      if (load.targetDepth <= MAX_PER_PAGE || firstPage.nextCursor === null) {
        return firstPage;
      }
      const members = [...firstPage.members];
      const seen: Record<string, true> = Object.create(null) as Record<string, true>;
      for (const member of members) seen[member.userId] = true;
      let nextCursor: string | null = firstPage.nextCursor;
      while (nextCursor !== null && members.length < load.targetDepth && load.seq === this.#seq) {
        const perPage = Math.min(MAX_PER_PAGE, load.targetDepth - members.length);
        const page = await this.#api.members(this.#orgId, {
          cursor: nextCursor,
          ...(load.q ? { q: load.q } : {}),
          perPage,
        });
        if (load.seq !== this.#seq) return undefined;
        for (const member of page.members) {
          if (!seen[member.userId]) {
            seen[member.userId] = true;
            members.push(member);
          }
        }
        const cursorStalled = page.nextCursor === nextCursor || page.members.length === 0;
        nextCursor = page.nextCursor;
        if (cursorStalled) break;
      }
      if (load.seq !== this.#seq) return undefined;
      return { members, nextCursor };
    } catch (error) {
      if (load.seq !== this.#seq) return undefined;
      throw error;
    }
  }

  /** Applies the member page from a full `OrgAdmin.load()` if it is still current. */
  applyFullLoad(load: FullMemberLoad, page: OrgMembersPage): void {
    if (load.seq !== this.#seq) return;
    if (load.targetDepth === 0) this.#loadedMore = false;
    this.members = page.members;
    this.nextCursor = page.nextCursor;
    this.loadedQuery = load.q;
    this.error = false;
    this.errorKind = null;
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
      if (ssoOrgOf(error) !== undefined && this.#hooks?.onSso) {
        this.#hooks.onSso();
        return;
      }
      this.error = true;
      this.errorKind = append ? 'append' : 'replace';
      if (isSignedOut(error)) this.#hooks?.onSignedOut?.(error);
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
