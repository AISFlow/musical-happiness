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

import { ReaderMarks } from './reader-marks.svelte.ts';
import { ReaderNarrowing } from './reader-narrowing.svelte.ts';
import { readerProblem, snapshotProblem } from './reader-problem.ts';

export class ReaderStore {
  readonly workspaceId: string;
  readonly #api: () => Promise<ReaderApi>;
  readonly marks = new ReaderMarks(this);
  readonly narrowing = new ReaderNarrowing(this);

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
  /** Imported items whose page could not be read; batches move past them and the screen names them. */
  unfetched = $state.raw<ReaderItem[]>([]);

  #doingCount = $state(0);
  /** The filter `items` and `nextCursor` are of: the last whose first page was read. */
  shown = $state.raw<ReaderFilter | undefined>(undefined);
  /** The items deleted here: a list asked for before a deletion never shows one again. */
  readonly #removed: Partial<Record<string, true>> = {};
  #listAsked = 0;
  #filterGen = 0;
  #itemAsked = 0;
  #feedsAsked = 0;
  /** The latest succeeded mutation per item so stale list/snapshot reads never clobber it. */
  readonly #mutated: Partial<Record<string, { at: number; item: ReaderItem }>> = {};
  /** Per-item serialization tail for overlapping `change()` writes. */
  readonly #changeQueue: Partial<Record<string, Promise<ReaderItem | undefined>>> = {};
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
    this.#quiet = text ? setTimeout(() => (this.notice = ''), 5000) : undefined;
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

  /** Asks the feeds and the counts again; an answer to an earlier asking is dropped. Asked `quiet`, says of no failure. */
  async loadFeeds(quiet = false): Promise<void> {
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
      if (!quiet && !this.#isLeft() && asked === this.#feedsAsked && !feeding.signal.aborted) {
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
    if (!more && filter !== this.filter) this.#filterGen += 1;
    const [asked, since] = [++this.#listAsked, this.#changes];
    this.#listing?.abort();
    const listing = new AbortController();
    [this.#listing, this.filter, this.listing] = [listing, filter, true];
    const paging = more && this.shown === filter;
    try {
      const api = await this.#api();
      if (this.#isLeft() || asked !== this.#listAsked) return;
      const cursor = paging ? (this.nextCursor ?? undefined) : undefined;
      const page = await api.items(
        this.workspaceId,
        { ...filter, cursor, limit: 30 },
        listing.signal,
      );
      if (this.#isLeft() || asked !== this.#listAsked) return;
      const kept = page.items.flatMap((row) => {
        if (this.#removed[row.id]) return [];
        const next = this.#since(row, since);
        const drop =
          next !== row &&
          (!inView(next, filter.view) ||
            (filter.tag !== undefined && !next.tags.includes(filter.tag)));
        return drop ? [] : [next];
      });
      this.items = paging ? [...this.items, ...kept] : kept;
      [this.nextCursor, this.shown] = [page.nextCursor, filter];
    } catch (error) {
      if (!this.#isLeft() && asked === this.#listAsked && !listing.signal.aborted) {
        this.say(readerProblem(error));
      }
    } finally {
      if (asked === this.#listAsked) this.listing = false;
    }
  }

  /** Opens an item, and marks it read; asked `again`, reads the one open and leaves its mark. Undefined closes it. */
  async show(itemId: string | undefined, again = false): Promise<void> {
    if (this.#isLeft()) return;
    const asked = ++this.#itemAsked;
    this.#opening?.abort();
    if (!itemId) this.open = undefined;
    if (!itemId || (!again && this.open?.item.id === itemId)) {
      this.opening = false;
      return;
    }
    await this.#read(itemId, asked, !again);
  }

  /** Reads the item `itemId` into `open`, for the asking `asked`: a later asking wins. */
  async #read(itemId: string, asked: number, opens = true): Promise<void> {
    const since = this.#changes;
    const opening = new AbortController();
    this.#opening = opening;
    this.opening = true;
    try {
      const api = await this.#api();
      if (this.#isLeft() || asked !== this.#itemAsked) return;
      const held = this.open?.item.id === itemId;
      const detail = await api.item(this.workspaceId, itemId, opening.signal, held);
      if (this.#isLeft() || asked !== this.#itemAsked) return;
      const reconciled = this.#since(detail.item, since);
      this.open = { ...detail, item: reconciled };
      if (opens && !reconciled.isRead) void this.change(reconciled, { isRead: true });
    } catch (error) {
      if (!this.#isLeft() && asked === this.#itemAsked && !opening.signal.aborted) {
        const refused = isBackendError(error) && [403, 404].includes(error.status);
        // Read again, the article open stays through a passing trouble.
        if (refused || this.open?.item.id !== itemId) this.open = undefined;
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

  /** Changes an item, and gives it as it is then, or none. Overlapping writes to one run in order: a later failure keeps an earlier write. */
  change(item: ReaderItem, change: ReaderItemChange): Promise<ReaderItem | undefined> {
    if (this.#isLeft()) return Promise.resolve(undefined);
    const prev = this.#changeQueue[item.id] ?? Promise.resolve();
    const tracked = prev
      .then(async () => {
        if (this.#isLeft() || this.#removed[item.id]) return undefined;
        try {
          const api = await this.#api();
          if (this.#isLeft() || this.#removed[item.id]) return undefined;
          const changed = await api.patchItem(this.workspaceId, item.id, change);
          if (this.#isLeft() || this.#removed[item.id]) return undefined;
          this.#mutated[item.id] = { at: ++this.#changes, item: changed };
          this.#replace(changed);
          void this.loadFeeds(true);
          return changed;
        } catch (error) {
          if (!this.#isLeft()) this.say(readerProblem(error));
          return undefined;
        }
      })
      .finally(() => {
        if (this.#changeQueue[item.id] === tracked) this.#changeQueue[item.id] = undefined;
      });
    this.#changeQueue[item.id] = tracked;
    return tracked;
  }

  async remove(item: ReaderItem): Promise<boolean> {
    const done = await this.#doing(
      (api) => api.deleteItem(this.workspaceId, item.id).then(() => true),
      () => m.reader_notice_deleted(),
    );
    if (!done || this.#isLeft()) return false;
    this.#removed[item.id] = true;
    this.#mutated[item.id] = undefined;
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

  async #reload(filter?: ReaderFilter): Promise<void> {
    const filterGen = this.#filterGen;
    await this.loadFeeds();
    if (this.#isLeft() || (!filter && filterGen !== this.#filterGen)) return;
    await this.list(filter ?? this.filter);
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
    await this.#reload({ view: 'inbox', feedId: feed.id });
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
    await this.#reload();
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
    await this.#reload();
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
    const highlights = update(this.open.highlights);
    this.open = { ...this.open, highlights };
    this.#replace({ ...this.open.item, highlightCount: highlights.length });
  }
  async highlight(
    passage: { start: number; end: number; text: string },
    note: string,
    color: HighlightColor,
  ): Promise<ReaderHighlight | undefined> {
    const itemId = this.open?.item.id;
    if (!itemId || this.#isLeft()) return undefined;
    const body = {
      quoteText: passage.text,
      note,
      color,
      startOffset: passage.start,
      endOffset: passage.end,
    };
    const made = await this.#doing(
      (api) => api.highlight(this.workspaceId, itemId, body),
      () => m.reader_notice_highlighted(),
    );
    if (!made || this.#isLeft()) return undefined;
    this.#withHighlights(itemId, (all) => [...all.filter((one) => one.id !== made.id), made]);
    return made;
  }
  #place(h: ReaderHighlight): { itemId: string; highlightId: string } {
    return { itemId: h.itemId, highlightId: h.id };
  }
  async deleteHighlight(highlight: ReaderHighlight): Promise<void> {
    const done = await this.#doing(
      (api) => api.deleteHighlight(this.workspaceId, this.#place(highlight)).then(() => true),
      () => m.reader_notice_unhighlighted(),
    );
    if (!done || this.#isLeft()) return;
    this.#withHighlights(highlight.itemId, (all) => all.filter((one) => one.id !== highlight.id));
  }
  /** Changes the note or colour of the reader's own highlight; whether it was kept. */
  async editHighlight(
    highlight: ReaderHighlight,
    change: { note?: string; color?: HighlightColor },
  ): Promise<boolean> {
    const kept = await this.#doing(
      (api) => api.patchHighlight(this.workspaceId, this.#place(highlight), change),
      () => m.reader_notice_highlight_saved(),
    );
    if (!kept || this.#isLeft()) return false;
    this.#withHighlights(highlight.itemId, (all) =>
      all.map((one) => (one.id === kept.id ? kept : one)),
    );
    return true;
  }
  /** Renames a feed or files it under another folder (empty for none); whether it was kept. */
  async editFeed(feed: ReaderFeed, patch: { title?: string; folder?: string }): Promise<boolean> {
    const kept = await this.#doing(
      (api) => api.patchFeed(this.workspaceId, feed.id, patch),
      (saved) => m.reader_notice_feed_saved({ title: saved.title }),
    );
    if (!kept || this.#isLeft()) return false;
    this.feeds = this.feeds.map((one) => (one.id === kept.id ? kept : one));
    void this.loadFeeds();
    return true;
  }
  async makeCard(highlight: ReaderHighlight): Promise<void> {
    const made = await this.#doing(
      (api) => api.makeCard(this.workspaceId, this.#place(highlight), 'qa'),
      (card) => (card.created ? m.reader_notice_card_made() : m.reader_notice_card_kept()),
    );
    if (!made || this.#isLeft()) return;
    this.#withHighlights(highlight.itemId, (all) =>
      all.map((one) => (one.id === made.highlight.id ? made.highlight : one)),
    );
  }

  /** Imports OPML feeds or exported bookmarks (nothing fetched) and refreshes feeds and inbox. */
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
    await this.#reload({ view: 'inbox' });
    return done;
  }

  /** Imported items still without a fetched page, capped at one batch (`SNAPSHOTS_AT_ONCE`). */
  get withoutPages(): ReaderItem[] {
    const unfetched = this.unfetched.map((item) => item.id);
    return this.items
      .filter((item) => wantsSnapshot(item) && !unfetched.includes(item.id))
      .slice(0, SNAPSHOTS_AT_ONCE);
  }

  /** Fetches pages for up to `SNAPSHOTS_AT_ONCE` unfetched items, reconciling newer mutations and noting misses. */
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
      snapshotProblem,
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

  /** Reconciles a stale read started at `since` against any newer succeeded mutation of the same item. */
  #since(read: ReaderItem, since: number): ReaderItem {
    const newer = this.#mutated[read.id];
    if (!newer || newer.at <= since) return read;
    const { isRead, isStarred, isArchived, tags } = newer.item;
    return { ...read, isRead, isStarred, isArchived, tags };
  }
}
