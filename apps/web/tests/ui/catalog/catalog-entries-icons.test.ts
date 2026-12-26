import { cleanup, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CatalogDrawer from '$lib/features/catalog/CatalogDrawer.svelte';
import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import CatalogShelf from '$lib/features/catalog/CatalogShelf.svelte';
import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { CATEGORY_ICONS, NO_FILTERS } from '$lib/features/catalog/catalog.ts';
import EntryDrawer from '$lib/features/catalog/EntryDrawer.svelte';
import RecapCard from '$lib/features/catalog/RecapCard.svelte';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import type {
  Catalog,
  CatalogCategory,
  CatalogEntry,
  CatalogsApi,
} from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(async () => {
  releaseOverlayEntries();
  cleanup();
  await new Promise((resolve) => setTimeout(resolve, 25));
});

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
        sort: 'visited',
        title: 'Catalog',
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

  it('renders Lucide SVG icons in CatalogShelf, RecapCard, CatalogDrawer, and EntryDrawer while preserving custom icons', () => {
    const catalogs = [
      makeCatalog('c-dining', 'dining', ''),
      makeCatalog('c-cafe', 'cafe_drink', ''),
      makeCatalog('c-book', 'book', ''),
      makeCatalog('c-film', 'film', ''),
      makeCatalog('c-art', 'exhibition', ''),
      makeCatalog('c-other', 'other', ''),
      makeCatalog('c-custom', 'dining', '★'),
    ];

    const shelf = render(CatalogShelf, {
      props: {
        catalogs,
        status: 'ready',
        selected: undefined,
        onNew: vi.fn(),
        onEdit: vi.fn(),
        onRetry: vi.fn(),
      },
    });
    const chips = [...shelf.container.querySelectorAll('[data-testid="catalog-chip"]')];
    expect(chips).toHaveLength(7);
    expect(shelf.container.querySelector('[data-testid="catalog-chip-all"] svg')).not.toBeNull();
    for (let i = 0; i < 6; i += 1) {
      expect(chips[i]?.querySelector('svg')).not.toBeNull();
    }
    expect(chips[6]?.querySelector('svg')).toBeNull();
    expect(chips[6]?.textContent).toContain('★');
    shelf.unmount();

    const recap = render(RecapCard, {
      props: {
        recap: undefined,
        status: 'loading',
        year: 2026,
        catalog: catalogs[0],
        coverUrl: () => undefined,
        onOpen: vi.fn(),
      },
    });
    expect(recap.container.querySelector('.title svg')).not.toBeNull();
    recap.unmount();

    const api = { coverUrl: () => undefined } as unknown as CatalogsApi;
    const hub = new CatalogHub(api, 'w');
    hub.catalogs = catalogs;

    const drawer = render(CatalogDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        catalog: catalogs[1],
        returnFocus: () => null,
        onSaved: vi.fn(),
        onDeleted: vi.fn(),
      },
    });
    expect(drawer.baseElement.querySelector('.icon-preview svg')).not.toBeNull();
    const catOption = drawer.baseElement.querySelector('[data-testid="catalog-category"] option');
    expect(catOption?.textContent).not.toMatch(/^\s/);
    drawer.unmount();

    const entryDrawer = render(EntryDrawer, {
      props: {
        open: true,
        hub,
        workspace: fakeWorkspace(),
        entry: undefined,
        catalogId: 'c-dining',
        returnFocus: () => null,
        onChanged: vi.fn(),
      },
    });
    expect(entryDrawer.baseElement.querySelector('.catalog-mark svg')).not.toBeNull();
    const firstSelectOption = entryDrawer.baseElement.querySelector(
      '[data-testid="catalog-entry-catalog"] option',
    );
    expect(firstSelectOption?.textContent.trim()).toBe('c-dining');
    entryDrawer.unmount();
  });
});
