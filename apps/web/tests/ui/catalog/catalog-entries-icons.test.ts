import { cleanup, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { CATEGORY_ICONS, NO_FILTERS } from '$lib/features/catalog/catalog.ts';
import type {
  Catalog,
  CatalogCategory,
  CatalogEntry,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

function makeCatalog(id: string, category: CatalogCategory, icon = ''): Catalog {
  return {
    id,
    workspaceId: 'w',
    title: id,
    icon,
    category,
    description: '',
    sortOrder: 0,
    createdBy: 'u',
    createdAt: 1,
    updatedAt: 1,
    entryCount: 1,
    placedCount: 0,
  };
}

function makeEntry(id: string, catalogId: string): CatalogEntry {
  return {
    id,
    workspaceId: 'w',
    catalogId,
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

function fakeWorkspace(): Workspace {
  return {
    info: { role: 'admin' },
    me: { id: 'u' },
  } as unknown as Workspace;
}

describe('CatalogEntries fallback icons', () => {
  it('renders Lucide SVG icons when catalog icon is empty and preserves custom user icons', () => {
    const api = { coverUrl: () => undefined } as unknown as CatalogsApi;
    const hub = new CatalogHub(api, 'w');
    hub.catalogs = [
      makeCatalog('c-dining', 'dining', CATEGORY_ICONS.dining),
      makeCatalog('c-cafe', 'cafe_drink', CATEGORY_ICONS.cafe_drink),
      makeCatalog('c-book', 'book', CATEGORY_ICONS.book),
      makeCatalog('c-film', 'film', CATEGORY_ICONS.film),
      makeCatalog('c-art', 'exhibition', CATEGORY_ICONS.exhibition),
      makeCatalog('c-other', 'other', CATEGORY_ICONS.other),
      makeCatalog('c-custom', 'dining', 'D'),
    ];
    hub.entries = hub.catalogs.map((cat) => makeEntry(`e-${cat.id}`, cat.id));
    hub.entriesStatus = 'ready';

    const { container } = render(CatalogEntries, {
      props: {
        hub,
        workspace: fakeWorkspace(),
        view: 'gallery',
        filters: NO_FILTERS,
        onOpen: vi.fn(),
        onAdd: vi.fn(),
        onRetry: vi.fn(),
      },
    });

    const placeholders = [...container.querySelectorAll('.placeholder')];
    expect(placeholders).toHaveLength(7);
    for (const emoji of ['🍜', '☕', '📚', '🎬', '🖼️', '⭐']) {
      expect(container.textContent).not.toContain(emoji);
    }
    for (let i = 0; i < 6; i += 1) {
      expect(placeholders[i]?.querySelector('svg')).not.toBeNull();
    }
    expect(placeholders[6]?.querySelector('svg')).toBeNull();
    expect(placeholders[6]?.textContent.trim()).toBe('D');
  });
});
