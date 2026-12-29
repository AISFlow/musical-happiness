/**
 * Server HTTP implementation of `/api/v1/w/{workspaceId}/reader/*`, loaded on first use
 * (`ServerRequests.reader`) so that no other chunk carries the reader's client.
 */
import type { FsrsCardKind } from '../state/fsrs-types.ts';
import { isUnreached, type Offline } from '../state/offline.svelte.ts';
import type {
  HighlightColor,
  NewReaderHighlight,
  ReaderApi,
  ReaderCardText,
  ReaderFeed,
  ReaderFeedList,
  ReaderHighlight,
  ReaderHighlightCard,
  ReaderItem,
  ReaderItemChange,
  ReaderItemDetail,
  ReaderItemPage,
  ReaderItemQuery,
  ReaderImported,
  ReaderRefresh,
  ReaderRefreshAll,
  ReaderSnapshots,
} from '../state/reader-types.ts';

import type { Schemas } from './convert.ts';
import type { Http, RequestOptions } from './http.ts';
import { underWorkspace } from './requests.ts';
import { fileForm } from './upload-name.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type ReaderTypesAgree = All<
  [
    Same<ReaderFeed, Schemas['ReaderFeed']>,
    Same<ReaderFeedList, Schemas['ReaderFeedList']>,
    Same<ReaderItem, Schemas['ReaderItem']>,
    Same<ReaderItemPage, Schemas['ReaderItemPage']>,
    Same<ReaderItemDetail, Schemas['ReaderItemDetail']>,
    Same<ReaderHighlight, Schemas['ReaderHighlight']>,
    Same<ReaderRefresh, Schemas['ReaderRefresh']>,
    Same<ReaderRefreshAll, Schemas['ReaderRefreshAll']>,
    Same<ReaderHighlightCard, Schemas['ReaderHighlightCard']>,
    Same<ReaderImported, Schemas['ReaderImported']>,
    Same<ReaderSnapshots, Schemas['ReaderSnapshots']>,
  ]
>;

type Place = { itemId: string; highlightId: string };

export class ServerReader implements ReaderApi {
  readonly #http: Http;
  readonly #offline: Offline;

  constructor(http: Http, offline: Offline) {
    this.#http = http;
    this.#offline = offline;
  }

  #ask<T>(
    path: Parameters<typeof underWorkspace>[0],
    params: Record<string, string>,
    options: RequestOptions = {},
  ): Promise<T> {
    return this.#http.request<T>(underWorkspace(path), params, options);
  }

  feeds(workspaceId: string, signal?: AbortSignal): Promise<ReaderFeedList> {
    return this.#ask('/reader/feeds', { workspaceId }, signal ? { signal } : {});
  }

  subscribe(workspaceId: string, url: string, folder = ''): Promise<ReaderFeed> {
    const json: Schemas['CreateReaderFeed'] = { url, folder };
    return this.#ask('/reader/feeds', { workspaceId }, { method: 'POST', json });
  }

  patchFeed(
    workspaceId: string,
    readerFeedId: string,
    patch: { title?: string; folder?: string },
  ): Promise<ReaderFeed> {
    const json: Schemas['PatchReaderFeed'] = patch;
    return this.#ask(
      '/reader/feeds/{readerFeedId}',
      { workspaceId, readerFeedId },
      { method: 'PATCH', json },
    );
  }

  async deleteFeed(workspaceId: string, readerFeedId: string): Promise<void> {
    await this.#ask(
      '/reader/feeds/{readerFeedId}',
      { workspaceId, readerFeedId },
      { method: 'DELETE' },
    );
  }

  refreshFeed(workspaceId: string, readerFeedId: string, force: boolean): Promise<ReaderRefresh> {
    return this.#ask(
      '/reader/feeds/{readerFeedId}/refresh',
      { workspaceId, readerFeedId },
      { method: 'POST', query: { force: force ? 'true' : undefined } },
    );
  }

  refreshAll(workspaceId: string): Promise<ReaderRefreshAll> {
    return this.#ask('/reader/refresh', { workspaceId }, { method: 'POST' });
  }

  clip(workspaceId: string, url: string, tags: string[] = []): Promise<ReaderItemDetail> {
    const json: Schemas['ClipReaderUrl'] = { url, tags };
    return this.#ask('/reader/clips', { workspaceId }, { method: 'POST', json });
  }

  items(
    workspaceId: string,
    query: ReaderItemQuery,
    signal?: AbortSignal,
  ): Promise<ReaderItemPage> {
    return this.#ask(
      '/reader/items',
      { workspaceId },
      {
        query: {
          view: query.view,
          feedId: query.feedId,
          tag: query.tag,
          q: query.q?.trim() || undefined,
          unread: query.unread ? 'true' : undefined,
          cursor: query.cursor,
          limit: query.limit,
        },
        ...(signal ? { signal } : {}),
      },
    );
  }

  item(
    workspaceId: string,
    readerItemId: string,
    signal?: AbortSignal,
    held?: boolean,
  ): Promise<ReaderItemDetail> {
    return this.#offline.read(
      { kind: 'readerArticles', workspaceId, ids: [readerItemId] },
      () =>
        this.#ask<ReaderItemDetail>(
          '/reader/items/{readerItemId}',
          { workspaceId, readerItemId },
          signal ? { signal } : {},
        ),
      signal,
      held,
    );
  }

  progress(workspaceId: string, readerItemId: string): Promise<number | undefined> {
    return this.#offline.progress(workspaceId, readerItemId);
  }

  keepProgress(workspaceId: string, readerItemId: string, progress: number): void {
    this.#offline.keepProgress(workspaceId, readerItemId, progress);
  }

  /** Changes an item; without a connection, that it was read alone waits on this device. */
  async patchItem(
    workspaceId: string,
    readerItemId: string,
    change: ReaderItemChange,
  ): Promise<ReaderItem> {
    const json: Schemas['PatchReaderItem'] = change;
    const { isRead, ...others } = change;
    const askedAt = Date.now();
    try {
      const item = await this.#ask<ReaderItem>(
        '/reader/items/{readerItemId}',
        { workspaceId, readerItemId },
        { method: 'PATCH', json },
      );
      this.#offline.keepItem(item, isRead === undefined ? undefined : askedAt);
      return item;
    } catch (error) {
      const kept =
        isRead !== undefined && Object.keys(others).length === 0 && isUnreached(error)
          ? await this.#offline.readLater(workspaceId, readerItemId, isRead)
          : undefined;
      if (!kept) throw error;
      return kept;
    }
  }

  async deleteItem(workspaceId: string, readerItemId: string): Promise<void> {
    await this.#ask(
      '/reader/items/{readerItemId}',
      { workspaceId, readerItemId },
      { method: 'DELETE' },
    );
  }

  highlight(
    workspaceId: string,
    readerItemId: string,
    highlight: NewReaderHighlight,
  ): Promise<ReaderHighlight> {
    const json: Schemas['CreateReaderHighlight'] = highlight;
    return this.#ask(
      '/reader/items/{readerItemId}/highlights',
      { workspaceId, readerItemId },
      { method: 'POST', json },
    );
  }

  patchHighlight(
    workspaceId: string,
    { itemId, highlightId }: Place,
    change: { note?: string; color?: HighlightColor },
  ): Promise<ReaderHighlight> {
    const json: Schemas['PatchReaderHighlight'] = change;
    return this.#ask(
      '/reader/items/{readerItemId}/highlights/{highlightId}',
      { workspaceId, readerItemId: itemId, highlightId },
      { method: 'PATCH', json },
    );
  }

  async deleteHighlight(workspaceId: string, { itemId, highlightId }: Place): Promise<void> {
    await this.#ask(
      '/reader/items/{readerItemId}/highlights/{highlightId}',
      { workspaceId, readerItemId: itemId, highlightId },
      { method: 'DELETE' },
    );
  }

  makeCard(
    workspaceId: string,
    { itemId, highlightId }: Place,
    cardKind: FsrsCardKind,
    text: ReaderCardText = {},
  ): Promise<ReaderHighlightCard> {
    const json: Schemas['CreateHighlightCard'] = { cardKind, ...text };
    return this.#ask(
      '/reader/items/{readerItemId}/highlights/{highlightId}/fsrs-card',
      { workspaceId, readerItemId: itemId, highlightId },
      { method: 'POST', json },
    );
  }

  importOpml(workspaceId: string, file: File): Promise<ReaderImported> {
    const form = fileForm(file);
    return this.#ask('/reader/import-opml', { workspaceId }, { method: 'POST', form });
  }

  importBookmarks(workspaceId: string, file: File): Promise<ReaderImported> {
    const form = fileForm(file);
    return this.#ask('/reader/import-bookmarks', { workspaceId }, { method: 'POST', form });
  }

  snapshot(workspaceId: string, itemIds: string[]): Promise<ReaderSnapshots> {
    const json: Schemas['SnapshotReaderItems'] = { itemIds };
    return this.#ask(
      '/reader/import-bookmarks/snapshots',
      { workspaceId },
      { method: 'POST', json },
    );
  }
}
