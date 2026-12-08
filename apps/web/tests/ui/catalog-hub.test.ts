import { describe, expect, it } from 'vitest';

import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import type {
  CatalogEntry,
  CatalogEntryPage,
  CatalogEntryQuery,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';

function entry(id: string): CatalogEntry {
  return {
    id,
    workspaceId: 'w',
    catalogId: 'c',
    title: id,
    subtitle: '',
    ratingHalf: null,
    oneLiner: '',
    notes: '',
    experiencedOn: '',
    tags: [],
    lat: null,
    lng: null,
    placeName: '',
    formattedAddress: '',
    region: '',
    countryCode: null,
    mapsUrl: '',
    cover: null,
    createdBy: 'u',
    createdAt: 1,
    updatedAt: 1,
  };
}

interface Asked {
  query: CatalogEntryQuery;
  signal: AbortSignal | undefined;
  answer: (page: CatalogEntryPage) => void;
  refuse: (error: Error) => void;
}

/** An API whose lists are answered when the test says, in any order. */
function slowApi(asked: Asked[]): CatalogsApi {
  const never = () => Promise.reject(new Error('not asked for'));
  return {
    listEntries: (_workspaceId, query, signal) =>
      new Promise<CatalogEntryPage>((resolve, reject) => {
        asked.push({ query, signal, answer: resolve, refuse: reject });
      }),
    listCatalogs: never,
    createCatalog: never,
    updateCatalog: never,
    deleteCatalog: never,
    createEntry: never,
    updateEntry: never,
    deleteEntry: never,
    putCover: never,
    removeCover: never,
    coverUrl: () => undefined,
    recap: never,
  };
}

describe('CatalogHub', () => {
  it('drops an answer that comes after a later query was asked', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const first = hub.loadEntries({ q: 'ramen' });
    const second = hub.loadEntries({ q: 'sushi' });
    const [early, late] = asked;
    expect(early?.signal?.aborted).toBe(true);
    late?.answer({ entries: [entry('sushi')], nextCursor: null });
    await second;
    early?.answer({ entries: [entry('ramen')], nextCursor: 'more' });
    await first;
    expect(hub.entries.map((shown) => shown.id)).toEqual(['sushi']);
    expect(hub.next).toBeNull();
    expect(hub.entriesStatus).toBe('ready');
  });

  it('appends the next page of the same query, each entry once', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const loaded = hub.loadEntries({ tag: 'coffee' });
    asked[0]?.answer({ entries: [entry('a'), entry('b')], nextCursor: 'b' });
    await loaded;
    const more = hub.loadMore();
    expect(asked[1]?.query).toEqual({ tag: 'coffee', cursor: 'b' });
    asked[1]?.answer({ entries: [entry('b'), entry('c')], nextCursor: null });
    await more;
    expect(hub.entries.map((shown) => shown.id)).toEqual(['a', 'b', 'c']);
    expect(hub.next).toBeNull();
  });

  it('forgets a page asked for before the filters changed', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const loaded = hub.loadEntries({});
    asked[0]?.answer({ entries: [entry('a')], nextCursor: 'a' });
    await loaded;
    const more = hub.loadMore();
    const changed = hub.loadEntries({ year: 2025 });
    asked[2]?.answer({ entries: [entry('y')], nextCursor: null });
    await changed;
    asked[1]?.answer({ entries: [entry('stale')], nextCursor: null });
    await more;
    expect(hub.entries.map((shown) => shown.id)).toEqual(['y']);
    expect(hub.loadingMore).toBe(false);
  });

  it('says a next page could not be read, until it is asked for again', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const loaded = hub.loadEntries({});
    asked[0]?.answer({ entries: [entry('a')], nextCursor: 'a' });
    await loaded;
    const failed = hub.loadMore();
    asked[1]?.refuse(new Error('offline'));
    await failed;
    expect(hub.moreFailed).toBe(true);
    expect(hub.entries.map((shown) => shown.id)).toEqual(['a']);
    expect(hub.next).toBe('a');
    const again = hub.loadMore();
    expect(hub.moreFailed).toBe(false);
    asked[2]?.answer({ entries: [entry('b')], nextCursor: null });
    await again;
    expect(hub.entries.map((shown) => shown.id)).toEqual(['a', 'b']);
  });
});
