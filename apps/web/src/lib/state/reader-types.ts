/**
 * The reader of a workspace (`/api/v1/w/{workspaceId}/reader/*`): the pages its members
 * clip, kept as Markdown to read offline, the RSS and Atom feeds they subscribe to, and
 * the passages they mark. A personal space has none: the server is never asked to
 * fetch anything of it.
 */
import type { FsrsCardKind, FsrsCardView } from './fsrs-types.ts';
import { isOwnSpace, type WorkspaceInfo } from './workspace-types.ts';

export type ReaderSourceKind = 'clip' | 'rss';
export type HighlightColor = 'yellow' | 'green' | 'blue' | 'pink';
export type ReaderView = 'inbox' | 'starred' | 'archive' | 'all';
export type ReaderRefreshOutcome = 'refreshed' | 'not_modified' | 'cooling_down' | 'failed';

export const HIGHLIGHT_COLORS: readonly HighlightColor[] = ['yellow', 'green', 'blue', 'pink'];

export interface ReaderFeed {
  id: string;
  workspaceId: string;
  createdBy: string | null;
  title: string;
  feedUrl: string;
  siteUrl: string;
  folder: string;
  lastFetchedAt: number | null;
  /** Why its last refresh failed (a code), or empty. */
  lastError: string;
  unreadCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface ReaderCounts {
  inboxUnread: number;
  inbox: number;
  starred: number;
  archived: number;
  total: number;
}

export interface ReaderFeedList {
  feeds: ReaderFeed[];
  counts: ReaderCounts;
  feedLimit: number;
  itemLimit: number;
}

export interface ReaderItem {
  id: string;
  workspaceId: string;
  feedId: string | null;
  savedBy: string | null;
  sourceKind: ReaderSourceKind;
  url: string;
  canonicalUrl: string;
  title: string;
  siteName: string;
  author: string;
  excerpt: string;
  readingMinutes: number;
  publishedAt: number | null;
  isRead: boolean;
  isStarred: boolean;
  isArchived: boolean;
  tags: string[];
  highlightCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface ReaderItemPage {
  items: ReaderItem[];
  nextCursor: string | null;
}

export interface ReaderHighlight {
  id: string;
  itemId: string;
  createdBy: string;
  /** Whether the caller marked it: only its author changes it. */
  mine: boolean;
  quoteText: string;
  note: string;
  color: HighlightColor;
  /** Where it begins in the text the reader shows, in UTF-16 code units. */
  startOffset: number;
  endOffset: number;
  /** The caller's card of it, shown to its author alone. */
  fsrsCardId: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface ReaderItemDetail {
  item: ReaderItem;
  contentMarkdown: string;
  highlights: ReaderHighlight[];
}

export interface ReaderRefresh {
  feed: ReaderFeed;
  outcome: ReaderRefreshOutcome;
  added: number;
}

export interface ReaderRefreshAll {
  refreshed: ReaderRefresh[];
  remaining: number;
}

export interface ReaderHighlightCard {
  highlight: ReaderHighlight;
  card: FsrsCardView;
  created: boolean;
}

/** Why an entry of an import was skipped, or what the import noticed of it. */
export type ColdStartWarningCode =
  | 'refused_address'
  | 'no_address'
  | 'too_long'
  | 'unreadable'
  | 'too_deep'
  | 'left_out'
  | 'refused_entry'
  | 'unfinished';

export interface ColdStartWarning {
  code: ColdStartWarningCode;
  /** The entry, by its title or address; empty for the file. */
  entry: string;
}

/** What an import of feeds (OPML) or bookmarks did: nothing of it was fetched. */
export interface ReaderImported {
  added: number;
  existing: number;
  skipped: number;
  overLimit: number;
  warnings: ColdStartWarning[];
  warningsLeftOut: number;
}

export interface ReaderSnapshotMissed {
  itemId: string;
  code: string;
}

/** The items whose pages were asked for, as they are after, and those not read. */
export interface ReaderSnapshots {
  items: ReaderItem[];
  missed: ReaderSnapshotMissed[];
}

/** The most items one request for snapshots names. */
export const SNAPSHOTS_AT_ONCE = 5;

/** Whether an import kept `item` with no page read yet: a clip without its own address. */
export function wantsSnapshot(item: ReaderItem): boolean {
  return item.sourceKind === 'clip' && item.canonicalUrl === '';
}

/** What the reader lists: a view, narrowed to a feed, a tag or words. */
export interface ReaderFilter {
  view: ReaderView;
  feedId?: string | undefined;
  tag?: string | undefined;
  q?: string | undefined;
}

export const NO_READER_COUNTS: ReaderCounts = {
  inboxUnread: 0,
  inbox: 0,
  starred: 0,
  archived: 0,
  total: 0,
};

/** Whether `item` belongs in the list of `view`. */
export function inView(item: ReaderItem, view: ReaderView): boolean {
  if (view === 'inbox') return !item.isArchived;
  if (view === 'starred') return item.isStarred;
  if (view === 'archive') return item.isArchived;
  return true;
}

export interface ReaderItemQuery {
  view?: ReaderView | undefined;
  feedId?: string | undefined;
  tag?: string | undefined;
  q?: string | undefined;
  unread?: boolean | undefined;
  cursor?: string | undefined;
  limit?: number | undefined;
}

export interface ReaderItemChange {
  isRead?: boolean;
  isStarred?: boolean;
  isArchived?: boolean;
  tags?: string[];
}

export interface NewReaderHighlight {
  quoteText: string;
  note?: string;
  color?: HighlightColor;
  startOffset: number;
  endOffset: number;
}

/** What a card made of a highlight says instead of what the server would draft, and its deck. */
export interface ReaderCardText {
  front?: string;
  back?: string;
  deckContainerId?: string | null;
}

export interface ReaderApi {
  feeds(workspaceId: string, signal?: AbortSignal): Promise<ReaderFeedList>;
  subscribe(workspaceId: string, url: string, folder?: string): Promise<ReaderFeed>;
  patchFeed(
    workspaceId: string,
    feedId: string,
    patch: { title?: string; folder?: string },
  ): Promise<ReaderFeed>;
  deleteFeed(workspaceId: string, feedId: string): Promise<void>;
  refreshFeed(workspaceId: string, feedId: string, force: boolean): Promise<ReaderRefresh>;
  refreshAll(workspaceId: string): Promise<ReaderRefreshAll>;
  clip(workspaceId: string, url: string, tags?: string[]): Promise<ReaderItemDetail>;
  items(workspaceId: string, query: ReaderItemQuery, signal?: AbortSignal): Promise<ReaderItemPage>;
  /** With `held`, for one on the screen already: no copy takes its place. */
  item(
    workspaceId: string,
    itemId: string,
    signal?: AbortSignal,
    held?: boolean,
  ): Promise<ReaderItemDetail>;
  patchItem(workspaceId: string, itemId: string, change: ReaderItemChange): Promise<ReaderItem>;
  /** How far the item was read on this device, 0 to 1; undefined where nothing is known of it. */
  progress?(workspaceId: string, itemId: string): Promise<number | undefined>;
  keepProgress?(workspaceId: string, itemId: string, progress: number): void;
  deleteItem(workspaceId: string, itemId: string): Promise<void>;
  highlight(
    workspaceId: string,
    itemId: string,
    highlight: NewReaderHighlight,
  ): Promise<ReaderHighlight>;
  patchHighlight(
    workspaceId: string,
    place: { itemId: string; highlightId: string },
    change: { note?: string; color?: HighlightColor },
  ): Promise<ReaderHighlight>;
  deleteHighlight(
    workspaceId: string,
    place: { itemId: string; highlightId: string },
  ): Promise<void>;
  makeCard(
    workspaceId: string,
    place: { itemId: string; highlightId: string },
    cardKind: FsrsCardKind,
    text?: ReaderCardText,
  ): Promise<ReaderHighlightCard>;
  /** Subscribes to the feeds of an OPML file, none of them read yet. */
  importOpml(workspaceId: string, file: File): Promise<ReaderImported>;
  /** Keeps the bookmarks of an export (HTML or CSV), no page fetched. */
  importBookmarks(workspaceId: string, file: File): Promise<ReaderImported>;
  /** Fetches the pages of imported items, at most `SNAPSHOTS_AT_ONCE`. */
  snapshot(workspaceId: string, itemIds: string[]): Promise<ReaderSnapshots>;
}

export interface ReaderOfBackend {
  /** The reader of a shared workspace, imported on first use; none in a personal space. */
  readonly reader?: () => Promise<ReaderApi>;
}

/**
 * The reader of the workspace `info` describes, for one who works in it: none in a
 * personal space (nothing of it is fetched), none for a guest, none before it is known.
 */
export function readerIn(
  backend: ReaderOfBackend,
  info: WorkspaceInfo | undefined,
): (() => Promise<ReaderApi>) | undefined {
  if (!backend.reader || !info || isOwnSpace(info) || info.role === 'guest') return undefined;
  return backend.reader;
}
