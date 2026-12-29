/** Entries, a catalog that answers a page at a time, and its list, for the tests of the catalog. */
import { render } from '@testing-library/svelte';
import { vi } from 'vitest';

import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import {
  NO_FILTERS,
  PAGE_SIZE,
  type CatalogSort,
  type CatalogView,
} from '$lib/features/catalog/catalog.ts';
import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import type {
  CatalogEntry,
  CatalogEntryQuery,
  CatalogRecap,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** The pages after the first, held until they are let go. */
export function heldPages() {
  let letGo: () => void = () => undefined;
  let refuse: (why: Error) => void = () => undefined;
  const held = new Promise<undefined>((resolve, reject) => {
    letGo = () => {
      resolve(undefined);
    };
    refuse = reject;
  });
  return { gate: () => held, letGo, refuse };
}

export function entry(id: string, change: Partial<CatalogEntry> = {}): CatalogEntry {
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

export function recapOf(change: Partial<CatalogRecap> = {}): CatalogRecap {
  return {
    year: 2026,
    totalCount: 12,
    placedCount: 7,
    ratedCount: 12,
    photoCount: 3,
    averageRatingHalf: 8.2,
    ratingHistogram: [0, 0, 0, 0, 0, 0, 0, 4, 8, 0],
    monthlyCounts: [2, 0, 4, 0, 0, 6, 0, 0, 0, 0, 0, 0],
    topEntries: [entry('onion', { title: 'Onion', ratingHalf: 9 })],
    topCountries: [{ name: 'KR', count: 7 }],
    topRegions: [{ name: 'Seongsu', count: 5 }],
    firstDay: '2026-01-02',
    lastDay: '2026-06-30',
    ...change,
  };
}

/** A catalog that answers `all` as the server does, a page of the size asked for at a time. */
export function hubOf(
  all: readonly CatalogEntry[],
  /** What the pages after the first wait for; one that throws refuses them. */
  gate: () => Promise<undefined> | undefined = () => undefined,
) {
  const listEntries = vi.fn(async (_ws: string, query: CatalogEntryQuery) => {
    if (query.cursor) await gate();
    const from = Number(query.cursor ?? 0);
    const end = from + (query.limit ?? PAGE_SIZE);
    return {
      entries: all.slice(from, end),
      nextCursor: end < all.length ? String(end) : null,
    };
  });
  const api = { listEntries, coverUrl: () => undefined } as unknown as CatalogsApi;
  return { hub: new CatalogHub(api, 'w'), listEntries };
}

export const many = (count: number) =>
  Array.from({ length: count }, (_, at) => entry(`e${String(at).padStart(3, '0')}`));

/** Shows the entries of `hub`; what `render` gives, to change the order or to leave. */
export function show(hub: CatalogHub, sort: CatalogSort, view: CatalogView = 'gallery') {
  const known = { info: { role: 'admin' }, me: { id: 'u' }, backend: {} };
  const workspace = known as unknown as Workspace;
  return render(CatalogEntries, {
    hub,
    workspace,
    view,
    filters: { ...NO_FILTERS },
    sort,
    title: 'Cafés',
    onOpen: vi.fn(),
    onAdd: vi.fn(),
    onRetry: vi.fn(),
  });
}

/** What a file holds, its byte order mark too, which `Blob.text()` leaves out. */
export function textOf(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const bytes = reader.result;
      if (bytes instanceof ArrayBuffer) {
        resolve(new TextDecoder('utf-8', { ignoreBOM: true }).decode(bytes));
      } else reject(new Error('no bytes were read'));
    };
    reader.onerror = () => {
      reject(new Error('the file could not be read'));
    };
    reader.readAsArrayBuffer(file);
  });
}
