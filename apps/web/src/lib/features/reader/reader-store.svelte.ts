/**
 * What the reader of a workspace shows: its feeds and counts, a list of items by view,
 * feed, tag and words, a page at a time, and the item open with its highlights.
 *
 * Every list and every item is asked again as the filter or the item changes; an answer
 * to a question that was asked before the last one is dropped, and the request given
 * up, so that a slow answer never draws over a newer one.
 */
import { importProblem } from '$lib/state/import-problem.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/problems.ts';
import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';
import {
  inView,
  NO_READER_COUNTS,
  SNAPSHOTS_AT_ONCE,
  wantsSnapshot,
  type HighlightColor,
  type ReaderApi,
  type ReaderFeed,
  type ReaderFilter,
  type ReaderHighlight,
  type ReaderItem,
  type ReaderItemChange,
  type ReaderItemDetail,
  type ReaderImported,
} from '$lib/state/reader-types.ts';

import { readerProblem } from './reader-problem.ts';

export class ReaderStore {
  readonly workspaceId: string;
  readonly #api: () => Promise<ReaderApi>;

  feeds = $state.raw<ReaderFeed[]>([]);
  counts = $state.raw(NO_READER_COUNTS);
  filter = $state.raw<ReaderFilter>({ view: 'inbox' });
  items = $state.raw<ReaderItem[]>([]);
  nextCursor = $state<string | null>(null);
  listing = $state(false);
  open = $state.raw<ReaderItemDetail | undefined>(undefined);
  opening = $state(false);
  /** What the last action said, for the live region; empty when nothing, and again after a while. */
  notice = $state('');
  /**
   * The items imported without a page whose page was tried and could not be read: a
   * batch of pages moves on past them, and the screen names them.
   */
  unfetched = $state.raw<ReaderItem[]>([]);

  #doingCount = $state(0);
  /** The filter `items` and `nextCursor` are of: the last whose first page was read. */
  #shown: ReaderFilter | undefined;
  /** The items deleted here: a list asked for before a deletion never shows one again. */
  readonly #removed: Partial<Record<string, true>> = {};
  #listAsked = 0;
  #itemAsked = 0;
  #feedsAsked = 0;
  /** Of each item, the last change asked: an earlier answer coming later is dropped. */
  readonly #changeAsked: Partial<Record<string, number>> = {};
  #changes = 0;
  #left = false;
  #feeding: AbortController | undefined;
  #listing: AbortController | undefined;
  #opening: AbortController | undefined;
  #quiet: ReturnType<typeof setTimeout> | undefined;

  constructor(workspaceId: string, api: () => Promise<ReaderApi>) {
    this.workspaceId = workspaceId;
    this.#api = api;
  }

  /** Whether any mutation is currently in flight (ref-counted across overlapping actions). */
  get busy(): boolean {
    return this.#doingCount > 0;
  }

  /** Whether the reader was disposed (method avoids TS false narrowing across awaits). */
  #isLeft(): boolean {
    return this.#left;
  }

  /** Says `text` in the live region, for five seconds. */
  say(text: string): void {
    clearTimeout(this.#quiet);
    if (this.#isLeft()) return;
    this.notice = text;
    this.#quiet = text
      ? setTimeout(() => {
          this.notice = '';
        }, 5000)
      : undefined;
  }

  /** Gives up what is being asked: the reader was left. */
  dispose(): void {
    this.#left = true;
    clearTimeout(this.#quiet);
    this.#feeding?.abort();
    this.#listing?.abort();
    this.#opening?.abort();
    this.#listAsked += 1;
    this.#itemAsked += 1;
    this.#feedsAsked += 1;
  }

  /** Asks the feeds and the counts again; an answer to an earlier asking is dropped. */
  async loadFeeds(): Promise<void> {
    if (this.#isLeft()) return;
    const asked = ++this.#feedsAsked;
    this.#feeding?.abort();
    const feeding = new AbortController();
    this.#feeding = feeding;
    try {
      const api = await this.#api();
      if (this.#isLeft() || asked !== this.#feedsAsked) return;
      const list = await api.feeds(this.workspaceId, feeding.signal);
      if (this.#isLeft() || asked !== this.#feedsAsked) return;
      this.feeds = list.feeds;
      this.counts = list.counts;
    } catch (error) {
      if (!this.#isLeft() && asked === this.#feedsAsked && !feeding.signal.aborted) {
        this.say(readerProblem(error));
      }
    }
  }

  /**
   * Lists the items of `filter` from the first page, or the next page of the list shown.
   * A next page is of the filter whose first page was read: asked of another (one whose
   * first page failed), it reads that filter's first page.
   */
  async list(filter: ReaderFilter = this.filter, more = false): Promise<void> {
    if (this.#isLeft()) return;
    const asked = ++this.#listAsked;
    this.#listing?.abort();
    const listing = new AbortController();
    this.#listing = listing;
    this.filter = filter;
    this.listing = true;
    const paging = more && this.#shown === filter;
    try {
      const api = await this.#api();
      if (this.#isLeft() || asked !== this.#listAsked) return;
      const cursor = paging ? (this.nextCursor ?? undefined) : undefined;
      const query = { ...filter, cursor, limit: 30 };
      const page = await api.items(this.workspaceId, query, listing.signal);
      if (this.#isLeft() || asked !== this.#listAsked) return;
      const kept = page.items.filter((item) => !this.#removed[item.id]);
      this.items = paging ? [...this.items, ...kept] : kept;
      this.nextCursor = page.nextCursor;
      this.#shown = filter;
    } catch (error) {
      if (!this.#isLeft() && asked === this.#listAsked && !listing.signal.aborted) {
        this.say(readerProblem(error));
      }
    } finally {
      if (asked === this.#listAsked) this.listing = false;
    }
  }

  /** Opens an item, and marks it read. Undefined closes it. */
  async show(itemId: string | undefined): Promise<void> {
    if (this.#isLeft()) return;
    const asked = ++this.#itemAsked;
    this.#opening?.abort();
    if (!itemId) {
      this.open = undefined;
      this.opening = false;
      return;
    }
    if (this.open?.item.id === itemId) {
      this.opening = false;
      return;
    }
    await this.#read(itemId, asked);
  }

  /** Reads the item `itemId` into `open`, for the asking `asked`: a later asking wins. */
  async #read(itemId: string, asked: number): Promise<void> {
    const opening = new AbortController();
    this.#opening = opening;
    this.opening = true;
    try {
      const api = await this.#api();
      if (this.#isLeft() || asked !== this.#itemAsked) return;
      const detail = await api.item(this.workspaceId, itemId, opening.signal);
      if (this.#isLeft() || asked !== this.#itemAsked) return;
      this.open = detail;
      if (!detail.item.isRead) void this.change(detail.item, { isRead: true });
    } catch (error) {
      if (!this.#isLeft() && asked === this.#itemAsked && !opening.signal.aborted) {
        this.open = undefined;
        this.say(readerProblem(error));
      }
    } finally {
      if (asked === this.#itemAsked) this.opening = false;
    }
  }

  #replace(item: ReaderItem): void {
    this.items = inView(item, this.filter.view)
      ? this.items.map((one) => (one.id === item.id ? item : one))
      : this.items.filter((one) => one.id !== item.id);
    if (this.open?.item.id === item.id) this.open = { ...this.open, item };
  }

  /** Changes an item; of two changes of one item, the answer to the later one stays. */
  async change(item: ReaderItem, change: ReaderItemChange): Promise<void> {
    if (this.#isLeft()) return;
    const asked = ++this.#changes;
    this.#changeAsked[item.id] = asked;
    try {
      const api = await this.#api();
      if (this.#isLeft()) return;
      const changed = await api.patchItem(this.workspaceId, item.id, change);
      if (this.#isLeft() || this.#changeAsked[item.id] !== asked) return;
      this.#replace(changed);
      void this.loadFeeds();
    } catch (error) {
      if (!this.#isLeft()) this.say(readerProblem(error));
    }
  }

  async remove(item: ReaderItem): Promise<boolean> {
    const done = await this.#doing(
      (api) => api.deleteItem(this.workspaceId, item.id).then(() => true),
      () => m.reader_notice_deleted(),
    );
    if (!done || this.#isLeft()) return false;
    this.#removed[item.id] = true;
    this.items = this.items.filter((one) => one.id !== item.id);
    this.unfetched = this.unfetched.filter((one) => one.id !== item.id);
    if (this.open?.item.id === item.id) this.open = undefined;
    void this.loadFeeds();
    return true;
  }

  /** Runs `action` while tracking busy state, saying `done` or the problem. */
  async #doing<T>(
    action: (api: ReaderApi) => Promise<T>,
    done: (value: T) => string,
    problem: (error: unknown) => string = readerProblem,
  ): Promise<T | undefined> {
    if (this.#isLeft()) return undefined;
    this.#doingCount += 1;
    this.say('');
    try {
      const api = await this.#api();
      if (this.#isLeft()) return undefined;
      const value = await action(api);
      if (this.#isLeft()) return undefined;
      this.say(done(value));
      return value;
    } catch (error) {
      if (!this.#isLeft()) this.say(problem(error));
      return undefined;
    } finally {
      this.#doingCount = Math.max(0, this.#doingCount - 1);
    }
  }

  async clip(url: string): Promise<ReaderItemDetail | undefined> {
    const kept = await this.#doing(
      (api) => api.clip(this.workspaceId, url.trim()),
      (detail) => m.reader_notice_clipped({ title: detail.item.title }),
    );
    if (!kept || this.#isLeft()) return undefined;
    void this.loadFeeds();
    await this.list({ view: 'inbox' });
    return kept;
  }

  async subscribe(url: string, folder = ''): Promise<ReaderFeed | undefined> {
    const feed = await this.#doing(
      (api) => api.subscribe(this.workspaceId, url.trim(), folder.trim()),
      (made) => m.reader_notice_subscribed({ title: made.title }),
    );
    if (!feed || this.#isLeft()) return undefined;
    await this.loadFeeds();
    if (this.#isLeft()) return undefined;
    await this.list({ view: 'inbox', feedId: feed.id });
    return feed;
  }

  async refreshAll(): Promise<boolean> {
    const all = await this.#doing(
      (api) => api.refreshAll(this.workspaceId),
      (done) =>
        m.reader_notice_refreshed({
          added: done.refreshed.reduce((sum, one) => sum + one.added, 0),
        }),
    );
    if (!all || this.#isLeft()) return false;
    await this.loadFeeds();
    if (this.#isLeft()) return false;
    await this.list(this.filter);
    return true;
  }

  async refreshFeed(feed: ReaderFeed): Promise<boolean> {
    const done = await this.#doing(
      (api) => api.refreshFeed(this.workspaceId, feed.id, true),
      (refresh) =>
        refresh.outcome === 'failed'
          ? m.reader_problem_unreadable()
          : m.reader_notice_refreshed({ added: refresh.added }),
    );
    if (!done || this.#isLeft()) return false;
    await this.loadFeeds();
    if (this.#isLeft()) return false;
    await this.list(this.filter);
    return done.outcome !== 'failed';
  }

  async unsubscribe(feed: ReaderFeed): Promise<boolean> {
    const done = await this.#doing(
      (api) => api.deleteFeed(this.workspaceId, feed.id).then(() => true),
      () => m.reader_notice_unsubscribed({ title: feed.title }),
    );
    if (!done || this.#isLeft()) return false;
    if (this.filter.feedId === feed.id) await this.list({ view: 'inbox' });
    if (this.#isLeft()) return false;
    await this.loadFeeds();
    return true;
  }

  #withHighlights(itemId: string, update: (all: ReaderHighlight[]) => ReaderHighlight[]): void {
    if (this.open?.item.id !== itemId) return;
    this.open = { ...this.open, highlights: update(this.open.highlights) };
  }

  async highlight(
    passage: { start: number; end: number; text: string },
    note: string,
    color: HighlightColor,
  ): Promise<ReaderHighlight | undefined> {
    const itemId = this.open?.item.id;
    if (!itemId || this.#isLeft()) return undefined;
    const made = await this.#doing(
      (api) =>
        api.highlight(this.workspaceId, itemId, {
          quoteText: passage.text,
          note,
          color,
          startOffset: passage.start,
          endOffset: passage.end,
        }),
      () => m.reader_notice_highlighted(),
    );
    if (!made || this.#isLeft()) return undefined;
    this.#withHighlights(itemId, (all) => [...all.filter((one) => one.id !== made.id), made]);
    return made;
  }

  async deleteHighlight(highlight: ReaderHighlight): Promise<void> {
    const place = { itemId: highlight.itemId, highlightId: highlight.id };
    const done = await this.#doing(
      (api) => api.deleteHighlight(this.workspaceId, place).then(() => true),
      () => m.reader_notice_unhighlighted(),
    );
    if (!done || this.#isLeft()) return;
    this.#withHighlights(highlight.itemId, (all) => all.filter((one) => one.id !== highlight.id));
  }

  /** Changes the note or the colour of the reader's own highlight; whether it was kept. */
  async editHighlight(
    highlight: ReaderHighlight,
    change: { note: string; color: HighlightColor },
  ): Promise<boolean> {
    const place = { itemId: highlight.itemId, highlightId: highlight.id };
    const kept = await this.#doing(
      (api) => api.patchHighlight(this.workspaceId, place, change),
      () => m.reader_notice_highlight_saved(),
    );
    if (!kept || this.#isLeft()) return false;
    this.#withHighlights(highlight.itemId, (all) =>
      all.map((one) => (one.id === kept.id ? kept : one)),
    );
    return true;
  }

  /** Renames a feed or files it under another folder (empty for none); whether it was kept. */
  async editFeed(feed: ReaderFeed, patch: { title: string; folder: string }): Promise<boolean> {
    const kept = await this.#doing(
      (api) => api.patchFeed(this.workspaceId, feed.id, patch),
      (saved) => m.reader_notice_feed_saved({ title: saved.title }),
    );
    if (!kept || this.#isLeft()) return false;
    this.feeds = this.feeds.map((one) => (one.id === kept.id ? kept : one));
    return true;
  }

  async makeCard(highlight: ReaderHighlight, kind: FsrsCardKind = 'qa'): Promise<void> {
    const place = { itemId: highlight.itemId, highlightId: highlight.id };
    const made = await this.#doing(
      (api) => api.makeCard(this.workspaceId, place, kind),
      (card) => (card.created ? m.reader_notice_card_made() : m.reader_notice_card_kept()),
    );
    if (!made || this.#isLeft()) return;
    this.#withHighlights(highlight.itemId, (all) =>
      all.map((one) => (one.id === made.highlight.id ? made.highlight : one)),
    );
  }

  /**
   * Imports the feeds of an OPML file, or the bookmarks of an export, nothing of them
   * fetched: what it did is said, and the feeds and the inbox are read again.
   */
  async importFile(kind: 'opml' | 'bookmarks', file: File): Promise<ReaderImported | undefined> {
    const done = await this.#doing(
      (api) =>
        kind === 'opml'
          ? api.importOpml(this.workspaceId, file)
          : api.importBookmarks(this.workspaceId, file),
      (imported) =>
        m.reader_notice_imported({
          added: imported.added,
          existing: imported.existing,
          skipped: imported.skipped + imported.overLimit,
        }),
      (error) => importProblem(error, readerProblem),
    );
    if (!done || this.#isLeft()) return undefined;
    await this.loadFeeds();
    if (this.#isLeft()) return done;
    await this.list({ view: 'inbox' });
    return done;
  }

  /**
   * The items listed that an import kept with no page read yet, as many as one request
   * reads: those whose page could not be read are passed over.
   */
  get withoutPages(): ReaderItem[] {
    const unfetched = this.unfetched.map((item) => item.id);
    return this.items
      .filter((item) => wantsSnapshot(item) && !unfetched.includes(item.id))
      .slice(0, SNAPSHOTS_AT_ONCE);
  }

  /**
   * Fetches the pages of `items` an import kept without one (at most five), each kept
   * after what the import noted of it. Whether every page was read. A page that could
   * not be read is named in `unfetched`, and its item left as it is: what was asked of
   * it meanwhile (a star) stays. One past the fetches a user may ask for was not tried.
   */
  async snapshot(items: readonly ReaderItem[]): Promise<boolean> {
    const ids = items
      .filter(wantsSnapshot)
      .slice(0, SNAPSHOTS_AT_ONCE)
      .map((item) => item.id);
    if (ids.length === 0) return false;
    const since = this.#changes;
    const done = await this.#doing(
      (api) => api.snapshot(this.workspaceId, ids),
      (read) =>
        read.missed.length === 0
          ? m.reader_notice_snapshots({ count: read.items.length })
          : m.reader_notice_snapshots_missed({ count: read.missed.length }),
      (error) =>
        isBackendError(error) && error.status === 429
          ? m.reader_problem_fetches_used()
          : readerProblem(error),
    );
    if (!done || this.#isLeft()) return false;
    const missed = done.missed.map((one) => one.itemId);
    const untried = done.missed.filter((one) => one.code === 'busy').map((one) => one.itemId);
    const gone = done.missed.filter((one) => one.code === 'gone').map((one) => one.itemId);
    const settled = (id: string) => ids.includes(id) && !untried.includes(id);
    // An item gone (deleted elsewhere) is offered no more, as one deleted here.
    for (const id of gone) this.#removed[id] = true;
    const there = (item: ReaderItem) => !gone.includes(item.id);
    this.items = this.items.filter(there);
    if (this.open && !there(this.open.item)) this.open = undefined;
    this.unfetched = [
      ...this.unfetched.filter((item) => !settled(item.id)),
      ...items.filter((item) => there(item) && settled(item.id) && missed.includes(item.id)),
    ];
    for (const item of done.items) {
      if (!missed.includes(item.id)) this.#replace(this.#since(item, since));
    }
    // The article read is shown again unless another is being opened: that one wins.
    const openId = this.open?.item.id;
    if (openId && ids.includes(openId) && !missed.includes(openId) && !this.opening) {
      this.#opening?.abort();
      await this.#read(openId, ++this.#itemAsked);
    }
    return done.missed.length === 0;
  }

  /** `read`, an item answered for a request sent after the change `since`: what was changed of it since stays. */
  #since(read: ReaderItem, since: number): ReaderItem {
    if ((this.#changeAsked[read.id] ?? 0) <= since) return read;
    const shown = this.items.find((one) => one.id === read.id) ?? this.open?.item;
    if (shown?.id !== read.id) return read;
    const { isRead, isStarred, isArchived, tags } = shown;
    return { ...read, isRead, isStarred, isArchived, tags };
  }
}
