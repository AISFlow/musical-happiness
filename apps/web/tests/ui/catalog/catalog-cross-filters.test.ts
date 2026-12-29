/** The recap, the tags and the taste map as ways into the entries, and the recap taken out. */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import CatalogFilterBar from '$lib/features/catalog/CatalogFilterBar.svelte';
import CatalogMap from '$lib/features/catalog/CatalogMap.svelte';
import RecapCard from '$lib/features/catalog/RecapCard.svelte';
import type { VectorMapPin } from '$lib/components/vector-map/types.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CatalogEntry } from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { entry, hubOf, recapOf, textOf } from './catalog-fixtures.ts';
import { filtersHost } from './filters-host.svelte.ts';

/** What the vector map is given; the map itself draws nothing without WebGL. */
const map = vi.hoisted(() => ({
  given: undefined as
    { pins: VectorMapPin[]; fitKey: string; onSelectPin: (id: string) => void } | undefined,
}));
vi.mock('$lib/components/vector-map/VectorMap.svelte', () => ({
  default: (_anchor: unknown, props: typeof map.given) => {
    map.given = props;
  },
}));

const press = (id: string, at = 0) => fireEvent.click(screen.getAllByTestId(id)[at] as Element);
const pressed = (id: string) =>
  screen
    .getAllByTestId(id)
    .filter((one) => one.getAttribute('aria-pressed') === 'true')
    .map(({ textContent }) => textContent.replace(/\s+/g, ' ').trim());

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function recapCard(props: object = {}) {
  const filters = filtersHost();
  const given = { recap: recapOf(), status: 'ready' as const, year: 2026, catalog: undefined };
  const rest = { coverUrl: () => undefined, onOpen: vi.fn(), filters };
  return { filters, ...render(RecapCard, { ...given, ...rest, ...props }) };
}

describe('the recap as filters', () => {
  it('narrows by a rating and a region, and lets go of each pressed again', async () => {
    const { filters } = recapCard();
    const bar = screen.getByRole('button', {
      name: m.catalog_recap_rating_filter({ stars: '4.5', count: '8' }),
    });
    await fireEvent.click(bar);
    expect(filters.minRatingHalf).toBe(9);
    expect(bar).toHaveAttribute('aria-pressed', 'true');
    await press('catalog-recap-region');
    expect(filters.q).toBe('Seongsu');
    expect(pressed('catalog-recap-region')).toEqual(['Seongsu 5']);
    await fireEvent.click(bar);
    await press('catalog-recap-region');
    expect(filters).toMatchObject({ minRatingHalf: 0, q: '' });
    // The search reads no country: one is told, not offered.
    expect(screen.getAllByTestId('catalog-recap-region')).toHaveLength(1);
    expect(screen.getByText('KR')).toBeVisible();
  });
});

describe('the recap taken out', () => {
  let saved: { name: string; file: Blob }[] = [];
  beforeEach(() => {
    saved = [];
    let file = new Blob();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
    URL.createObjectURL = vi.fn((blob: Blob) => ((file = blob), 'blob:recap'));
    URL.revokeObjectURL = vi.fn();
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      saved.push({ name: this.download, file });
    });
  });
  const said = () => screen.getByTestId('catalog-recap-said').textContent;

  it('is an SVG file named after it, and says where no PNG can be made', async () => {
    recapCard();
    await press('catalog-recap-svg');
    expect(saved.map(({ name }) => name)).toEqual(['All catalogs - 2026 in review.svg']);
    expect(saved[0]?.file.type).toBe('image/svg+xml;charset=utf-8');
    expect(await textOf(saved[0]?.file ?? new Blob())).toContain('Onion');
    expect(said()).toBe(m.catalog_recap_saved({ kind: 'SVG' }));

    vi.stubGlobal(
      'Image',
      class {
        decode = () => Promise.reject(new Error('refused'));
      },
    );
    await press('catalog-recap-png');
    await waitFor(() => {
      expect(said()).toBe(m.catalog_recap_png_failed());
    });
    expect(saved).toHaveLength(1);
    expect(screen.getByTestId('catalog-recap-png')).toHaveAttribute('aria-busy', 'false');
  });

  it('is copied as Markdown', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    recapCard();
    await press('catalog-recap-copy');
    expect(writeText).toHaveBeenCalledWith(
      expect.stringContaining('# All catalogs · 2026 in review\n\n- Entries: 12\n'),
    );
  });

  it('waits for the recap asked for, and is not offered of nothing', async () => {
    const { rerender } = recapCard({ status: 'loading' });
    for (const kind of ['svg', 'png', 'copy']) {
      expect(screen.getByTestId(`catalog-recap-${kind}`)).toBeDisabled();
    }
    await rerender({ status: 'ready', recap: recapOf({ totalCount: 0 }) });
    expect(screen.queryByTestId('catalog-recap-export')).toBeNull();
  });
});

describe('the filter bar', () => {
  it('shows the words another part searches for, and keeps those being typed', async () => {
    vi.useFakeTimers();
    try {
      const filters = filtersHost();
      render(CatalogFilterBar, { filters, sort: 'visited', view: 'gallery' });
      const search = screen.getByTestId('catalog-search');
      filters.q = 'Seongsu';
      await tick();
      expect(search).toHaveValue('Seongsu');
      await fireEvent.input(search, { target: { value: 'ramen' } });
      filters.minRatingHalf = 9;
      await tick();
      expect(search).toHaveValue('ramen');
      vi.advanceTimersByTime(250);
      expect(filters.q).toBe('ramen');
      filters.q = '';
      await tick();
      expect(search).toHaveValue('');
    } finally {
      vi.useRealTimers();
    }
  });

  it('narrows by a tag with one press, the tags staying where they are', async () => {
    const all = [['b', 'a'], ['a'], ['c', 'b', 'a']].map((tags, n) => entry(String(n), { tags }));
    const { hub, listEntries } = hubOf(all);
    await hub.loadEntries({});
    const filters = filtersHost();
    render(CatalogFilterBar, { filters, sort: 'visited', view: 'gallery', topTags: hub.topTags });
    const tags = () => screen.getAllByTestId('catalog-tag-chip').map((one) => one.textContent);
    expect(tags()).toEqual(['#a', '#b', '#c']);
    await press('catalog-tag-chip', 1);
    expect(filters.tag).toBe('b');
    expect(pressed('catalog-tag-chip')).toEqual(['#b']);
    const narrowed = { entries: all.slice(0, 1), nextCursor: null };
    listEntries.mockResolvedValue(narrowed);
    await hub.loadEntries({ tag: 'b' });
    expect(hub.topTags.map(({ tag }) => tag)).toEqual(['a', 'b', 'c']);
    // Those of another catalog are its own.
    await hub.loadEntries({ tag: 'b', catalogId: 'other' });
    expect(hub.topTags.map(({ tag }) => tag)).toEqual(['a', 'b']);
    await press('catalog-tag-chip', 1);
    expect(filters.tag).toBe('');
  });
});

describe('the taste map', () => {
  const place = (id: string, lat: number, change: Partial<CatalogEntry>) =>
    entry(id, { lat, lng: 127, ...change });
  const places = [
    place('onion', 37.5, { region: 'Seongsu', ratingHalf: 9 }),
    place('fritz', 37.501, { region: 'Seongsu', ratingHalf: 7 }),
    place('nudake', 37.502, { region: 'Seongsu' }),
    place('busan', 35.1, { region: 'Haeundae', ratingHalf: 8 }),
  ];
  function tasteMap(entries: CatalogEntry[], mapBasemap?: () => Promise<object>) {
    const workspace = { backend: { mapBasemap } } as unknown as Workspace;
    const onOpen = vi.fn();
    render(CatalogMap, { workspace, entries, catalogName: () => 'Cafés', onOpen });
    return { onOpen };
  }
  const listed = (id: string) =>
    screen.queryAllByTestId(id).map((one) => one.firstElementChild?.textContent);

  it('gathers near places in clusters, each opened to its places, without a map', async () => {
    const { onOpen } = tasteMap(places);
    expect(listed('catalog-map-place')).toHaveLength(4);
    await press('catalog-map-mode-clusters');
    expect(listed('catalog-map-cluster')).toEqual(['Seongsu']);
    expect(listed('catalog-map-place')).toEqual(['busan']);
    await press('catalog-map-cluster');
    const panel = screen.getByTestId('catalog-map-cluster-panel');
    expect(panel).toHaveTextContent('3 places · Average 4.0★ Best rated: onion');
    expect(listed('catalog-map-cluster-entry')).toEqual(['onion', 'fritz', 'nudake']);
    await press('catalog-map-cluster-entry', 1);
    const chosen = await screen.findByTestId('catalog-map-chosen');
    expect(chosen.parentElement).toHaveFocus();
    expect(within(chosen).getByTestId('catalog-map-google')).toBeVisible();
    await fireEvent.click(within(chosen).getByRole('button', { name: m.catalog_open_entry() }));
    expect(onOpen).toHaveBeenCalledWith(places[1]);
    await press('catalog-map-back');
    expect(screen.getByTestId('catalog-map-cluster-panel')).toBeVisible();
    await press('catalog-map-mode-pins');
    expect(screen.queryByTestId('catalog-map-cluster-panel')).toBeNull();
  });

  it('narrows the places to a region, and to all of them again', async () => {
    tasteMap(places);
    await press('catalog-map-place', 3);
    await press('catalog-map-region', 0);
    expect(pressed('catalog-map-region')).toEqual(['Seongsu 3']);
    expect(listed('catalog-map-place')).toEqual(['onion', 'fritz', 'nudake']);
    expect(screen.queryByTestId('catalog-map-chosen')).toBeNull();
    await press('catalog-map-all-places');
    expect(listed('catalog-map-place')).toHaveLength(4);
  });

  it('offers neither for a few places of one region', () => {
    tasteMap(places.slice(0, 3));
    expect(screen.queryByTestId('catalog-map-mode-clusters')).toBeNull();
    expect(screen.queryByTestId('catalog-map-regions')).toBeNull();
  });

  it('gives the map a pin a cluster, with its count, and goes where a region is', async () => {
    tasteMap(places, () => Promise.resolve({ basePath: '/tiles', available: true }));
    await waitFor(() => {
      expect(map.given?.pins.map(({ badge }) => badge)).toEqual(['4.5', '3.5', undefined, '4.0']);
    });
    const everywhere = map.given?.fitKey;
    await press('catalog-map-mode-clusters');
    expect(map.given?.pins).toMatchObject([
      { id: 'area:fritz', badge: '3', label: 'Seongsu · 3 places', selected: false },
      { id: 'busan', badge: '4.0' },
    ]);
    map.given?.onSelectPin('area:fritz');
    await tick();
    expect(screen.getByTestId('catalog-map-cluster-panel')).toBeVisible();
    expect(map.given?.pins[0]?.selected).toBe(true);
    map.given?.onSelectPin('busan');
    await tick();
    expect(screen.getByTestId('catalog-map-chosen')).toHaveTextContent('busan');
    await press('catalog-map-region', 1);
    expect(map.given?.fitKey).not.toBe(everywhere);
    expect(map.given?.pins.map(({ id }) => id)).toEqual(['busan']);
  });
});
