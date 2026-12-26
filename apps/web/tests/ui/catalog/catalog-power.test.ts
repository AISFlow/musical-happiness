/** The order of a catalog's entries, the filters of one press, and its entries taken out. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { catalogCsv, catalogMarkdown } from '$lib/features/catalog/catalog-export.ts';
import {
  NO_FILTERS,
  PAGE_SIZE,
  sortEntries,
  type CatalogSort,
} from '$lib/features/catalog/catalog.ts';
import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import CatalogFilterBar from '$lib/features/catalog/CatalogFilterBar.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CatalogEntry, CatalogEntryQuery, CatalogsApi } from '$lib/state/catalog-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { filtersHost } from './filters-host.svelte.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(navigator, 'clipboard');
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

const ids = (entries: readonly CatalogEntry[] | undefined) => entries?.map((one) => one.id);

/** A catalog that answers `all` as the server does, a page of the size asked for at a time. */
function hubOf(all: readonly CatalogEntry[], refuse: () => boolean = () => false) {
  const listEntries = vi.fn((_ws: string, query: CatalogEntryQuery) => {
    if (query.cursor && refuse()) return Promise.reject(new Error('refused'));
    const from = Number(query.cursor ?? 0);
    const end = from + (query.limit ?? PAGE_SIZE);
    return Promise.resolve({
      entries: all.slice(from, end),
      nextCursor: end < all.length ? String(end) : null,
    });
  });
  const api = { listEntries, coverUrl: () => undefined } as unknown as CatalogsApi;
  return { hub: new CatalogHub(api, 'w'), listEntries };
}

const many = (count: number) =>
  Array.from({ length: count }, (_, at) => entry(`e${String(at).padStart(3, '0')}`));

function show(hub: CatalogHub, sort: CatalogSort) {
  const workspace = { info: { role: 'admin' }, me: { id: 'u' } } as unknown as Workspace;
  return render(CatalogEntries, {
    hub,
    workspace,
    view: 'gallery',
    filters: { ...NO_FILTERS },
    sort,
    title: 'Cafés',
    onOpen: vi.fn(),
    onAdd: vi.fn(),
    onRetry: vi.fn(),
  });
}

describe('the order of the entries', () => {
  const listed = [
    entry('b10', { title: 'Bar 10', ratingHalf: 8, createdAt: 3 }),
    entry('none', { title: '가게', createdAt: 9 }),
    entry('b9', { title: 'Bar 9', ratingHalf: 10, createdAt: 5 }),
    entry('tie', { title: 'apple', ratingHalf: 8, createdAt: 5 }),
  ];

  it.each<[CatalogSort, string[]]>([
    ['visited', ['b10', 'none', 'b9', 'tie']],
    ['newest', ['none', 'b9', 'tie', 'b10']],
    ['rating', ['b9', 'b10', 'tie', 'none']],
    ['name', ['tie', 'b9', 'b10', 'none']],
  ])('lists by %s, equals as the server has them', (sort, order) => {
    expect(ids(sortEntries(listed, sort, 'en'))).toEqual(order);
    expect(ids(listed)).toEqual(['b10', 'none', 'b9', 'tie']);
  });

  it('reads every page before it sorts by what the server does not', async () => {
    const all = many(PAGE_SIZE + 2);
    const last = all.at(-1);
    if (last) last.ratingHalf = 10;
    const { hub } = hubOf(all);
    await hub.loadEntries({ limit: PAGE_SIZE });
    const { rerender } = show(hub, 'rating');
    await waitFor(() => {
      expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('e049');
    });
    expect(screen.getAllByTestId('catalog-card')).toHaveLength(PAGE_SIZE);
    await fireEvent.click(screen.getByTestId('catalog-more'));
    expect(screen.getAllByTestId('catalog-card')).toHaveLength(PAGE_SIZE + 2);
    expect(screen.queryByTestId('catalog-more')).toBeNull();
    // Another order starts from its first page again.
    await rerender({ sort: 'name' });
    expect(screen.getAllByTestId('catalog-card')).toHaveLength(PAGE_SIZE);
    expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('e000');
  });

  it('reads no more than the first page in the order of the server', async () => {
    const { hub, listEntries } = hubOf(many(PAGE_SIZE + 2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(listEntries).toHaveBeenCalledOnce();
  });
});

describe('every entry of a query', () => {
  it('is read once for those who ask at the same time', async () => {
    const { hub, listEntries } = hubOf(many(1100));
    await hub.loadEntries({ q: 'e', limit: PAGE_SIZE });
    const [one, other] = await Promise.all([hub.readAll(), hub.readAll()]);
    expect(one).toHaveLength(1100);
    expect(other).toBe(one);
    expect(listEntries.mock.calls.map(([, query]) => [query.q, query.cursor])).toEqual([
      ['e', undefined],
      ['e', '48'],
      ['e', '548'],
      ['e', '1048'],
    ]);
  });

  it('is not given in part where a page fails, and is once it can be read', async () => {
    let refused = true;
    const { hub } = hubOf(many(60), () => refused);
    await hub.loadEntries({ limit: PAGE_SIZE });
    expect(await hub.readAll()).toBeUndefined();
    expect(hub.moreFailed).toBe(true);
    refused = false;
    expect(await hub.readAll()).toHaveLength(60);
  });

  it('is not given for a query another took the place of', async () => {
    const { hub } = hubOf(many(60));
    await hub.loadEntries({ q: 'old', limit: PAGE_SIZE });
    const old = hub.readAll();
    await hub.loadEntries({ q: 'new', limit: PAGE_SIZE });
    expect(await old).toBeUndefined();
    expect(hub.entries).toHaveLength(PAGE_SIZE);
  });
});

describe('the filters of one press', () => {
  it('asks for the best rated, as the choice of ratings then says', async () => {
    render(CatalogFilterBar, { filters: filtersHost(), sort: 'visited', view: 'gallery' });
    const chip = screen.getByTestId('catalog-top-rated');
    const choice = screen.getByTestId('catalog-min-rating');
    await fireEvent.click(chip);
    expect(chip).toBeChecked();
    expect(choice).toHaveValue('9');
    await fireEvent.change(choice, { target: { value: '8' } });
    expect(chip).not.toBeChecked();
    await fireEvent.click(chip);
    await fireEvent.click(chip);
    expect(choice).toHaveValue('0');
  });

  it('offers an order where the entries are listed, not on the map', async () => {
    const props = { filters: filtersHost(), sort: 'visited' as const };
    const { rerender } = render(CatalogFilterBar, { ...props, view: 'list' });
    const choices = Array.from(screen.getByTestId('catalog-sort').querySelectorAll('option'));
    expect(choices.map((choice) => choice.value)).toEqual(['newest', 'rating', 'visited', 'name']);
    await rerender({ ...props, view: 'map' });
    expect(screen.queryByTestId('catalog-sort')).toBeNull();
  });
});

describe('the entries taken out', () => {
  const cafe = entry('cafe', {
    title: 'Café *One*',
    subtitle: 'Filter',
    ratingHalf: 9,
    oneLiner: 'Quiet\nmornings',
    experiencedOn: '2026-11-08',
    tags: ['coffee', 'seoul'],
    lat: 37.5,
    lng: 127.1,
    placeName: 'Seongsu',
  });

  it('writes a line of Markdown for each, without what is not kept', () => {
    expect(catalogMarkdown('My [cafés]', [cafe, entry('Bare')])).toBe(
      [
        '# My \\[cafés\\]',
        '',
        '- **Café \\*One\\*** (Filter) ★★★★½ — Quiet mornings · 2026-11-08 · ' +
          '[Seongsu](https://www.google.com/maps/search/?api=1&query=37.5%2C127.1) · #coffee #seoul',
        '- **Bare**',
        '',
      ].join('\n'),
    );
  });

  it('writes a CSV a spreadsheet reads as text, with a byte order mark', () => {
    const risky = entry('risky', {
      title: '=HYPERLINK("http://x")',
      subtitle: '+82 10',
      oneLiner: '-2+3',
      placeName: '@SUM(A1)',
      lat: -33.5,
      lng: 151,
    });
    const text = catalogCsv([cafe, risky], () => 'Cafés');
    expect(text.startsWith('\uFEFF')).toBe(true);
    const [, first, second] = text.split('\r\n');
    expect(first).toBe(
      '"Café *One*","Filter","Cafés",4.5,"Quiet\nmornings","2026-11-08","Seongsu",,37.5,127.1,"coffee, seoul",',
    );
    expect(second).toBe(
      '"\'=HYPERLINK(""http://x"")","\'+82 10","Cafés",,"\'-2+3",,"\'@SUM(A1)",,-33.5,151,,',
    );
  });

  it('copies every page in the order shown, and says how many', async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const { hub } = hubOf(many(PAGE_SIZE + 2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await fireEvent.click(screen.getByTestId('catalog-copy-markdown'));
    const said = screen.getByTestId('catalog-export-said');
    await waitFor(() => {
      expect(said).toHaveTextContent(m.catalog_export_copied({ count: PAGE_SIZE + 2 }));
    });
    const lines = writeText.mock.calls[0]?.[0].trimEnd().split('\n') ?? [];
    expect(lines).toHaveLength(PAGE_SIZE + 4);
    expect(lines.at(-1)).toBe('- **e049**');
    expect(screen.getAllByTestId('catalog-card')).toHaveLength(PAGE_SIZE);
  });

  it('takes nothing out where a page cannot be read, and says that', async () => {
    const saved = vi.fn(() => 'blob:x');
    URL.createObjectURL = saved;
    const { hub } = hubOf(many(PAGE_SIZE + 2), () => true);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await fireEvent.click(screen.getByTestId('catalog-export-csv'));
    await waitFor(() => {
      expect(screen.getByTestId('catalog-export-said')).toHaveTextContent(
        m.catalog_export_failed(),
      );
    });
    expect(saved).not.toHaveBeenCalled();
  });

  it('says so where the browser refuses the clipboard', async () => {
    const writeText = () => Promise.reject(new DOMException('no', 'NotAllowedError'));
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const { hub } = hubOf(many(2));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'visited');
    await fireEvent.click(screen.getByTestId('catalog-copy-markdown'));
    await waitFor(() => {
      expect(screen.getByTestId('catalog-export-said')).toHaveTextContent(
        m.catalog_export_refused(),
      );
    });
  });
});
