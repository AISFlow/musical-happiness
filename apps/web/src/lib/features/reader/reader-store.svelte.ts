/**
 * What the reader of a workspace shows: its feeds and counts, a list of items by view,
 * feed, tag and words, a page at a time, and the item open with its highlights.
 *
 * Every list and every item is asked again as the filter or the item changes; an answer
 * to a question that was asked before the last one is dropped, and the request given
 * up, so that a slow answer never draws over a newer one.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/problems.ts';
import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';
import type {
  HighlightColor,
  ReaderApi,
  ReaderCounts,
  ReaderFeed,
  ReaderHighlight,
  ReaderItem,
  ReaderItemChange,
  ReaderItemDetail,
  ReaderView,
} from '$lib/state/reader-types.ts';

export interface ReaderFilter {
  view: ReaderView;
  feedId?: string | undefined;
  tag?: string | undefined;
  q?: string | undefined;
}

const NO_COUNTS: ReaderCounts = { inboxUnread: 0, inbox: 0, starred: 0, archived: 0, total: 0 };

/** What a failure says to the reader, calmly. */
export function readerProblem(error: unknown): string {
  if (!isBackendError(error)) return m.reader_problem_offline();
  if (error.reason === 'reader_url_refused') return m.reader_problem_refused();
  if (error.reason === 'reader_fetch_failed') return m.reader_problem_unreadable();
  if (error.reason === 'plan_limit') return m.reader_problem_plan();
  if (error.status === 429) return m.reader_problem_busy();
  if (error.status === 400) return m.reader_problem_invalid();
  if (error.status === 403) return m.reader_problem_forbidden();
  if (error.status === 404) return m.reader_problem_gone();
  return m.reader_problem_offline();
}

export class ReaderStore {
  readonly workspaceId: string;
  readonly #api: () => Promise<ReaderApi>;

  feeds = $state<ReaderFeed[]>([]);
  counts = $state<ReaderCounts>(NO_COUNTS);
  filter = $state<ReaderFilter>({ view: 'inbox' });
  items = $state<ReaderItem[]>([]);
  nextCursor = $state<string | null>(null);
  listing = $state(false);
  open = $state<ReaderItemDetail | undefined>(undefined);
  opening = $state(false);
  /** What the last action said, for the live region; empty when nothing, and again after a while. */
  notice = $state('');
  busy = $state(false);

  #listAsked = 0;
  #itemAsked = 0;
  #feedsAsked = 0;
  /** Of each item, the last change asked: an earlier answer coming later is dropped. */
  readonly #changeAsked: Partial<Record<string, number>> = {};
  #changes = 0;
  #left = false;
  #listing: AbortController | undefined;
  #opening: AbortController | undefined;
  #quiet: ReturnType<typeof setTimeout> | undefined;

  constructor(workspaceId: string, api: () => Promise<ReaderApi>) {
    this.workspaceId = workspaceId;
    this.#api = api;
  }

  /** Says `text` in the live region, for five seconds. */
  say(text: string): void {
    clearTimeout(this.#quiet);
    if (this.#left) return;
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
    this.#listing?.abort();
    this.#opening?.abort();
    this.#listAsked += 1;
    this.#itemAsked += 1;
    this.#feedsAsked += 1;
  }

  /** Asks the feeds and the counts again; an answer to an earlier asking is dropped. */
  async loadFeeds(): Promise<void> {
    const asked = ++this.#feedsAsked;
    try {
      const list = await (await this.#api()).feeds(this.workspaceId);
      if (asked !== this.#feedsAsked) return;
      this.feeds = list.feeds;
      this.counts = list.counts;
    } catch (error) {
      if (asked === this.#feedsAsked) this.say(readerProblem(error));
    }
  }

  /** Lists the items of `filter` from the first page, or the next page of the list shown. */
  async list(filter: ReaderFilter = this.filter, more = false): Promise<void> {
    const asked = ++this.#listAsked;
    this.#listing?.abort();
    const listing = new AbortController();
    this.#listing = listing;
    this.filter = filter;
    this.listing = true;
    try {
      const api = await this.#api();
      const cursor = more ? (this.nextCursor ?? undefined) : undefined;
      const query = { ...filter, cursor, limit: 30 };
      const page = await api.items(this.workspaceId, query, listing.signal);
      if (asked !== this.#listAsked) return;
      this.items = more ? [...this.items, ...page.items] : page.items;
      this.nextCursor = page.nextCursor;
    } catch (error) {
      if (asked === this.#listAsked && !listing.signal.aborted) this.say(readerProblem(error));
    } finally {
      if (asked === this.#listAsked) this.listing = false;
    }
  }

  /** Opens an item, and marks it read. Undefined closes it. */
  async show(itemId: string | undefined): Promise<void> {
    const asked = ++this.#itemAsked;
    this.#opening?.abort();
    if (!itemId) {
      this.open = undefined;
      return;
    }
    if (this.open?.item.id === itemId) {
      this.opening = false;
      return;
    }
    const opening = new AbortController();
    this.#opening = opening;
    this.opening = true;
    try {
      const api = await this.#api();
      const detail = await api.item(this.workspaceId, itemId, opening.signal);
      if (asked !== this.#itemAsked) return;
      this.open = detail;
      if (!detail.item.isRead) void this.change(detail.item, { isRead: true });
    } catch (error) {
      if (asked === this.#itemAsked && !opening.signal.aborted) {
        this.open = undefined;
        this.say(readerProblem(error));
      }
    } finally {
      if (asked === this.#itemAsked) this.opening = false;
    }
  }

  #replace(item: ReaderItem): void {
    this.items = this.items.map((one) => (one.id === item.id ? item : one));
    if (this.open?.item.id === item.id) this.open = { ...this.open, item };
  }

  /** Changes an item; of two changes of one item, the answer to the later one stays. */
  async change(item: ReaderItem, change: ReaderItemChange): Promise<void> {
    const asked = ++this.#changes;
    this.#changeAsked[item.id] = asked;
    try {
      const changed = await (await this.#api()).patchItem(this.workspaceId, item.id, change);
      if (this.#changeAsked[item.id] !== asked) return;
      this.#replace(changed);
      void this.loadFeeds();
    } catch (error) {
      this.say(readerProblem(error));
    }
  }

  async remove(item: ReaderItem): Promise<boolean> {
    try {
      await (await this.#api()).deleteItem(this.workspaceId, item.id);
      this.items = this.items.filter((one) => one.id !== item.id);
      if (this.open?.item.id === item.id) this.open = undefined;
      void this.loadFeeds();
      return true;
    } catch (error) {
      this.say(readerProblem(error));
      return false;
    }
  }

  /** Runs `action` as the one thing being done, saying `done` or the problem. */
  async #doing<T>(
    action: (api: ReaderApi) => Promise<T>,
    done: (value: T) => string,
  ): Promise<T | undefined> {
    this.busy = true;
    this.say('');
    try {
      const value = await action(await this.#api());
      this.say(done(value));
      return value;
    } catch (error) {
      this.say(readerProblem(error));
      return undefined;
    } finally {
      this.busy = false;
    }
  }

  async clip(url: string): Promise<ReaderItemDetail | undefined> {
    const kept = await this.#doing(
      (api) => api.clip(this.workspaceId, url.trim()),
      (detail) => m.reader_notice_clipped({ title: detail.item.title }),
    );
    if (kept) {
      void this.loadFeeds();
      await this.list({ view: 'inbox' });
    }
    return kept;
  }

  async subscribe(url: string, folder = ''): Promise<ReaderFeed | undefined> {
    const feed = await this.#doing(
      (api) => api.subscribe(this.workspaceId, url.trim(), folder.trim()),
      (made) => m.reader_notice_subscribed({ title: made.title }),
    );
    if (feed) {
      await this.loadFeeds();
      await this.list({ view: 'inbox', feedId: feed.id });
    }
    return feed;
  }

  async refreshAll(): Promise<void> {
    const all = await this.#doing(
      (api) => api.refreshAll(this.workspaceId),
      (done) =>
        m.reader_notice_refreshed({
          added: done.refreshed.reduce((sum, one) => sum + one.added, 0),
        }),
    );
    if (all) {
      await this.loadFeeds();
      await this.list(this.filter);
    }
  }

  async refreshFeed(feed: ReaderFeed): Promise<void> {
    const done = await this.#doing(
      (api) => api.refreshFeed(this.workspaceId, feed.id, true),
      (refresh) =>
        refresh.outcome === 'failed'
          ? m.reader_problem_unreadable()
          : m.reader_notice_refreshed({ added: refresh.added }),
    );
    if (done) {
      await this.loadFeeds();
      await this.list(this.filter);
    }
  }

  async unsubscribe(feed: ReaderFeed): Promise<void> {
    const done = await this.#doing(
      (api) => api.deleteFeed(this.workspaceId, feed.id).then(() => true),
      () => m.reader_notice_unsubscribed({ title: feed.title }),
    );
    if (done) {
      if (this.filter.feedId === feed.id) await this.list({ view: 'inbox' });
      await this.loadFeeds();
    }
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
    if (!itemId) return undefined;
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
    if (made) this.#withHighlights(itemId, (all) => [...all, made]);
    return made;
  }

  async deleteHighlight(highlight: ReaderHighlight): Promise<void> {
    const place = { itemId: highlight.itemId, highlightId: highlight.id };
    const done = await this.#doing(
      (api) => api.deleteHighlight(this.workspaceId, place).then(() => true),
      () => m.reader_notice_unhighlighted(),
    );
    if (done)
      this.#withHighlights(highlight.itemId, (all) => all.filter((one) => one.id !== highlight.id));
  }

  async makeCard(highlight: ReaderHighlight, kind: FsrsCardKind = 'qa'): Promise<void> {
    const place = { itemId: highlight.itemId, highlightId: highlight.id };
    const made = await this.#doing(
      (api) => api.makeCard(this.workspaceId, place, kind),
      (card) => (card.created ? m.reader_notice_card_made() : m.reader_notice_card_kept()),
    );
    if (made) {
      this.#withHighlights(highlight.itemId, (all) =>
        all.map((one) => (one.id === made.highlight.id ? made.highlight : one)),
      );
    }
  }
}
