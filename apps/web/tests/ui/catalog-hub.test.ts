import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CatalogDrawer from '$lib/features/catalog/CatalogDrawer.svelte';
import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { NO_FILTERS } from '$lib/features/catalog/catalog.ts';
import EntryDrawer from '$lib/features/catalog/EntryDrawer.svelte';
import RecapCard from '$lib/features/catalog/RecapCard.svelte';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type {
  Catalog,
  CatalogEntry,
  CatalogEntryPage,
  CatalogEntryQuery,
  CatalogRecap,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(async () => {
  releaseOverlayEntries();
  cleanup();
  await new Promise((resolve) => setTimeout(resolve, 25));
});

function entry(id: string, change: Partial<CatalogEntry> = {}): CatalogEntry {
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
    ...change,
  };
}

function catalog(id: string, change: Partial<Catalog> = {}): Catalog {
  return {
    id,
    workspaceId: 'w',
    title: id,
    icon: '🍜',
    category: 'dining',
    description: '',
    sortOrder: 0,
    createdBy: 'owner',
    createdAt: 1,
    updatedAt: 1,
    entryCount: 0,
    placedCount: 0,
    ...change,
  };
}

function fakeWorkspace(role: 'admin' | 'member' | 'guest', userId: string): Workspace {
  return {
    info: { role },
    me: { id: userId },
  } as unknown as Workspace;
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
    importPlaces: never,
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

  it('aborts and drops stale loadCatalogs responses', async () => {
    const calls: {
      signal: AbortSignal | undefined;
      answer: (items: Catalog[]) => void;
    }[] = [];
    const api: CatalogsApi = {
      ...slowApi([]),
      listCatalogs: (_ws, signal) =>
        new Promise<Catalog[]>((resolve) => {
          calls.push({ signal, answer: resolve });
        }),
    };
    const hub = new CatalogHub(api, 'w');
    const first = hub.loadCatalogs();
    const second = hub.loadCatalogs();
    expect(calls[0]?.signal?.aborted).toBe(true);
    calls[1]?.answer([catalog('fresh')]);
    await second;
    calls[0]?.answer([catalog('stale')]);
    await first;
    expect(hub.catalogs.map((item) => item.id)).toEqual(['fresh']);
    expect(hub.catalogsStatus).toBe('ready');

    const third = hub.loadCatalogs();
    hub.stop();
    expect(calls[2]?.signal?.aborted).toBe(true);
    calls[2]?.answer([catalog('after-stop')]);
    await third;
    expect(hub.catalogs.map((item) => item.id)).toEqual(['fresh']);
  });

  it('only injects showEntry when matching the active catalog and filters', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const loaded = hub.loadEntries({ catalogId: 'c1', minRating: 4, tag: 'coffee' });
    const kept = entry('e1', { catalogId: 'c1', ratingHalf: 9, tags: ['coffee'] });
    asked[0]?.answer({ entries: [kept], nextCursor: null });
    await loaded;

    // Entry belonging to another catalog is ignored.
    hub.showEntry(entry('other-cat', { catalogId: 'c2', ratingHalf: 10, tags: ['coffee'] }));
    expect(hub.entries.map((one) => one.id)).toEqual(['e1']);

    // Entry failing active rating filter is ignored.
    hub.showEntry(entry('low-rate', { catalogId: 'c1', ratingHalf: 4, tags: ['coffee'] }));
    expect(hub.entries.map((one) => one.id)).toEqual(['e1']);

    // Editing an existing entry so it no longer matches removes it from the filtered list.
    hub.showEntry({ ...kept, ratingHalf: 4 });
    expect(hub.entries).toEqual([]);
  });
});

describe('RecapCard duplicate region/country keys', () => {
  it('renders cleanly when a region matches a country code', () => {
    const recap: CatalogRecap = {
      year: 2026,
      totalCount: 1,
      placedCount: 0,
      ratedCount: 1,
      photoCount: 0,
      averageRatingHalf: 10,
      ratingHistogram: [0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
      monthlyCounts: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      topEntries: [],
      topRegions: [{ name: 'KR', count: 1 }],
      topCountries: [{ name: 'KR', count: 1 }],
      firstDay: '2026-01-01',
      lastDay: '2026-01-01',
    };
    render(RecapCard, {
      props: {
        recap,
        status: 'ready',
        year: 2026,
        catalog: undefined,
        coverUrl: () => undefined,
        onOpen: vi.fn(),
      },
    });
    expect(screen.getAllByText('KR')).toHaveLength(2);
  });
});

describe('CatalogEntries error visibility in map view', () => {
  it('renders the load error and retry button instead of CatalogMap when entries failed', async () => {
    const asked: Asked[] = [];
    const hub = new CatalogHub(slowApi(asked), 'w');
    const failed = hub.loadEntries({ hasLocation: true, limit: 500 });
    asked[0]?.refuse(new Error('network down'));
    await failed;
    const onRetry = vi.fn();
    render(CatalogEntries, {
      props: {
        hub,
        workspace: fakeWorkspace('admin', 'owner'),
        view: 'map',
        sort: 'visited',
        title: 'Catalog',
        filters: NO_FILTERS,
        onOpen: vi.fn(),
        onAdd: vi.fn(),
        onRetry,
      },
    });
    expect(screen.getByRole('alert')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button'));
    expect(onRetry).toHaveBeenCalledOnce();
  });
});

describe('EntryDrawer & CatalogDrawer regressions', () => {
  it('preserves server-extracted placeName when retrying after a failed cover upload', async () => {
    const made = entry('made', {
      catalogId: 'c1',
      title: 'Onion',
      placeName: 'Onion Anguk',
      lat: 37.5776,
      lng: 126.9866,
      createdBy: 'owner',
    });
    const updateEntry = vi.fn();
    let putAttempts = 0;
    const api: CatalogsApi = {
      ...slowApi([]),
      createEntry: vi.fn().mockResolvedValue(made),
      updateEntry,
      putCover: vi.fn().mockImplementation(() => {
        putAttempts += 1;
        if (putAttempts === 1) {
          return Promise.reject(new BackendError(422, { detail: 'invalid image' }));
        }
        return Promise.resolve({
          ...made,
          cover: { contentType: 'image/png', version: 'v1' },
        });
      }),
    };
    const hub = new CatalogHub(api, 'w');
    hub.catalogs = [catalog('c1')];
    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('admin', 'owner'),
        entry: undefined,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });
    await fireEvent.input(screen.getByTestId('catalog-entry-title'), {
      target: { value: 'Onion' },
    });
    await fireEvent.input(screen.getByTestId('catalog-entry-location'), {
      target: {
        value: 'https://www.google.com/maps/place/Onion+Anguk/@37.5776,126.9866,17z',
      },
    });
    const photoInput = screen.getByTestId('catalog-entry-cover');
    await fireEvent.change(photoInput, {
      target: { files: [new File(['<svg/>'], 'bad.svg', { type: 'image/svg+xml' })] },
    });
    await fireEvent.click(screen.getByTestId('catalog-entry-save'));
    await waitFor(() => {
      expect(screen.getByTestId('catalog-entry-error').textContent).not.toBe('');
    });
    expect(screen.getByTestId<HTMLInputElement>('catalog-entry-place-name').value).toBe(
      'Onion Anguk',
    );
    await fireEvent.change(photoInput, {
      target: { files: [new File([new Uint8Array(16)], 'ok.png', { type: 'image/png' })] },
    });
    await fireEvent.click(screen.getByTestId('catalog-entry-save'));
    await waitFor(() => {
      expect(putAttempts).toBe(2);
    });
    expect(updateEntry).not.toHaveBeenCalled();
  });

  it('does not corrupt a reopened drawer when an earlier save settles late', async () => {
    let settleFirst!: (saved: CatalogEntry) => void;
    const entryA = entry('a', { catalogId: 'c1', title: 'First', createdBy: 'owner' });
    const entryB = entry('b', { catalogId: 'c1', title: 'Second', createdBy: 'owner' });
    const api: CatalogsApi = {
      ...slowApi([]),
      updateEntry: () =>
        new Promise<CatalogEntry>((resolve) => {
          settleFirst = resolve;
        }),
    };
    const hub = new CatalogHub(api, 'w');
    hub.catalogs = [catalog('c1')];
    const onChanged = vi.fn();
    const mounted = render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('admin', 'owner'),
        entry: entryA,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged,
      },
    });
    await fireEvent.input(screen.getByTestId('catalog-entry-title'), {
      target: { value: 'First edited' },
    });
    await fireEvent.click(screen.getByTestId('catalog-entry-save'));
    await mounted.rerender({
      open: false,
      hub,
      workspace: fakeWorkspace('admin', 'owner'),
      entry: entryA,
      catalogId: 'c1',
      returnFocus: () => null,
      onChanged,
    });
    await mounted.rerender({
      open: true,
      hub,
      workspace: fakeWorkspace('admin', 'owner'),
      entry: entryB,
      catalogId: 'c1',
      returnFocus: () => null,
      onChanged,
    });
    settleFirst({ ...entryA, title: 'First edited' });
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.getByTestId('catalog-entry-drawer')).toBeTruthy();
    expect(screen.getByTestId<HTMLInputElement>('catalog-entry-title').value).toBe('Second');
  });

  it('hides delete controls from non-owner plain members and shows them to creator or admin', () => {
    const hub = new CatalogHub(slowApi([]), 'w');
    const item = entry('e1', { catalogId: 'c1', createdBy: 'alice' });
    const cat = catalog('c1', { createdBy: 'alice' });
    hub.catalogs = [cat];

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('member', 'bob'),
        entry: item,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });
    expect(screen.queryByTestId('catalog-entry-delete')).toBeNull();
    releaseOverlayEntries();
    cleanup();

    render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('member', 'alice'),
        entry: item,
        catalogId: 'c1',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });
    expect(screen.getByTestId('catalog-entry-delete')).toBeTruthy();
    releaseOverlayEntries();
    cleanup();

    render(CatalogDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('member', 'bob'),
        catalog: cat,
        returnFocus: () => null,
        onSaved: vi.fn(),
        onDeleted: vi.fn(),
      },
    });
    expect(screen.queryByTestId('catalog-delete')).toBeNull();
    releaseOverlayEntries();
    cleanup();

    render(CatalogDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('admin', 'bob'),
        catalog: cat,
        returnFocus: () => null,
        onSaved: vi.fn(),
        onDeleted: vi.fn(),
      },
    });
    expect(screen.getByTestId('catalog-delete')).toBeTruthy();
  });

  it('dismisses ConfirmDialog on browser Back while keeping CatalogSheet open', async () => {
    const hub = new CatalogHub(slowApi([]), 'w');
    const cat = catalog('c1', { createdBy: 'alice' });
    hub.catalogs = [cat];
    render(CatalogDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace('member', 'alice'),
        catalog: cat,
        returnFocus: () => null,
        onSaved: vi.fn(),
        onDeleted: vi.fn(),
      },
    });
    await fireEvent.click(screen.getByTestId('catalog-delete'));
    await screen.findByTestId('confirm-dialog');
    history.back();
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    });
    expect(screen.getByTestId('catalog-drawer')).toBeTruthy();
  });
});
