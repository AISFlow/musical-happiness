/** The order of a catalog's entries, the filters of one press, and what is written of them. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { catalogCsv, catalogMarkdown } from '$lib/features/catalog/catalog-export.ts';
import {
  PAGE_SIZE,
  READ_MOST,
  sortEntries,
  type CatalogSort,
} from '$lib/features/catalog/catalog.ts';
import CatalogFilterBar from '$lib/features/catalog/CatalogFilterBar.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CatalogEntry } from '$lib/state/catalog-types.ts';

import { entry, heldPages, hubOf, many, show, textOf } from './catalog-fixtures.ts';
import { filtersHost } from './filters-host.svelte.ts';

afterEach(cleanup);

const ids = (entries: readonly CatalogEntry[]) => entries.map((one) => one.id);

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

  it('does not show a page sorted as if it were all of them', async () => {
    const all = many(PAGE_SIZE + 2);
    const [fifth, last] = [all[5], all.at(-1)];
    if (fifth) fifth.ratingHalf = 6;
    if (last) last.ratingHalf = 10;
    const { gate, letGo } = heldPages();
    const { hub } = hubOf(all, gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'rating');
    const state = await screen.findByTestId('catalog-sort-state');
    expect(state).toHaveTextContent(m.catalog_sort_reading());
    expect(screen.getByTestId('catalog-gallery')).toHaveAttribute('aria-busy', 'true');
    expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('e000');
    expect(screen.queryByTestId('catalog-more')).toBeNull();
    letGo();
    await waitFor(() => {
      expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('e049');
    });
    expect(screen.queryByTestId('catalog-sort-state')).toBeNull();
    expect(screen.getByTestId('catalog-gallery')).toHaveAttribute('aria-busy', 'false');
  });

  it('says so where a page cannot be read, and sorts once it can', async () => {
    let refused = true;
    const all = many(PAGE_SIZE + 2);
    const last = all.at(-1);
    if (last) last.title = 'a first';
    const { hub } = hubOf(all, () => {
      if (refused) throw new Error('refused');
    });
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'name');
    await waitFor(() => {
      expect(screen.getByTestId('catalog-sort-state')).toHaveTextContent(m.catalog_sort_failed());
    });
    expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('e000');
    refused = false;
    // A reader's press is a task of its own, never within the one that brought the answer.
    await new Promise((resolve) => setTimeout(resolve));
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    await waitFor(() => {
      expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('a first');
    });
  });

  it('is of the entries of other filters chosen while the first were still read', async () => {
    const all = many(PAGE_SIZE + 2);
    const last = all.at(-1);
    if (last) last.title = 'a first';
    const { gate, letGo } = heldPages();
    const { hub } = hubOf(all, gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'name');
    await screen.findByTestId('catalog-sort-state');
    await hub.loadEntries({ q: 'e', limit: PAGE_SIZE });
    letGo();
    await waitFor(() => {
      expect(screen.queryByTestId('catalog-sort-state')).toBeNull();
    });
    expect(screen.getAllByTestId('catalog-card')[0]).toHaveTextContent('a first');
  });

  it('reads no more than a full catalog, and says that it is not sorted', async () => {
    const { hub, listEntries } = hubOf(many(READ_MOST + 600));
    await hub.loadEntries({ limit: PAGE_SIZE });
    show(hub, 'name');
    await waitFor(() => {
      expect(screen.getByTestId('catalog-sort-state')).toHaveTextContent('10,000');
    });
    expect(hub.next).not.toBeNull();
    expect(listEntries.mock.calls.length).toBe(1 + Math.ceil((READ_MOST - PAGE_SIZE) / 500));
    expect(screen.getByTestId('catalog-gallery')).toHaveAttribute('aria-busy', 'false');
    expect(screen.getByTestId('catalog-more')).toBeEnabled();
    expect(await hub.readAll()).toBe('many');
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
    const { hub } = hubOf(many(60), () => {
      if (refused) throw new Error('refused');
    });
    await hub.loadEntries({ limit: PAGE_SIZE });
    expect(await hub.readAll()).toBe('failed');
    expect(hub.moreFailed).toBe(true);
    refused = false;
    expect(await hub.readAll()).toHaveLength(60);
  });

  it('is not given for a query another took the place of', async () => {
    const { hub } = hubOf(many(60));
    await hub.loadEntries({ q: 'old', limit: PAGE_SIZE });
    const old = hub.readAll();
    await hub.loadEntries({ q: 'new', limit: PAGE_SIZE });
    expect(await old).toBe('left');
    expect(hub.entries).toHaveLength(PAGE_SIZE);
  });

  it('is given up, and shown no more of, once the screen is left', async () => {
    const { gate, letGo } = heldPages();
    const { hub, listEntries } = hubOf(many(1100), gate);
    await hub.loadEntries({ limit: PAGE_SIZE });
    const all = hub.readAll();
    hub.stop();
    letGo();
    expect(await all).toBe('left');
    expect(hub.entries).toHaveLength(PAGE_SIZE);
    expect(listEntries).toHaveBeenCalledTimes(2);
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

  it('writes a CSV a spreadsheet reads as text, with a byte order mark', async () => {
    const risky = entry('risky', {
      title: '=HYPERLINK("http://x")',
      subtitle: '+82 10',
      oneLiner: '-2+3',
      placeName: '@SUM(A1)',
      lat: -33.5,
      lng: 151,
    });
    const text = await textOf(catalogCsv([cafe, risky], () => 'Cafés'));
    expect(text.startsWith('\uFEFF')).toBe(true);
    const [, first, second] = text.split('\r\n');
    expect(first).toBe(
      '"Café *One*","Filter","Cafés",4.5,"Quiet\nmornings","2026-11-08","Seongsu",,37.5,127.1,"coffee, seoul",',
    );
    expect(second).toBe(
      '"\'=HYPERLINK(""http://x"")","\'+82 10","Cafés",,"\'-2+3",,"\'@SUM(A1)",,-33.5,151,,',
    );
  });

  it('is made of many texts, and is one file', async () => {
    const parts: unknown[][] = [];
    vi.stubGlobal(
      'Blob',
      class extends Blob {
        constructor(texts: BlobPart[], options?: BlobPropertyBag) {
          super(texts, options);
          parts.push(texts);
        }
      },
    );
    const file = catalogCsv(many(1200), () => 'c');
    vi.unstubAllGlobals();
    expect(parts[0]).toHaveLength(4);
    expect(file.type).toBe('text/csv;charset=utf-8');
    const text = await textOf(file);
    expect(text.lastIndexOf('\uFEFF')).toBe(0);
    const lines = text.trimEnd().split('\r\n');
    expect(lines).toHaveLength(1201);
    expect([lines[500], lines[501], lines[1200]].map((line) => line?.slice(0, 6))).toEqual([
      '"e499"',
      '"e500"',
      '"e1199',
    ]);
  });
});
