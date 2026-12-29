/**
 * The ways into a catalog's entries (the recap's ratings and regions, the tags, the clusters
 * and regions of the taste map) and the recap taken out as a file, in a browser under the
 * page's own policy. The world in memory has no catalogs: the page is given some before it
 * starts, which answer a query as the server does.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Download, type Locator, type Page } from '@playwright/test';

import type { CatalogEntry, CatalogRecap, CatalogsApi } from '../src/lib/state/catalog-types.ts';

import { WORKSPACE } from './address.ts';

type Kept = Pick<CatalogEntry, 'title' | 'region' | 'ratingHalf' | 'lat' | 'lng' | 'tags'>;

const kept = (
  title: string,
  region: string,
  ratingHalf: number | null,
  [lat, lng]: [number | null, number | null],
  ...tags: string[]
): Kept => ({ title, region, ratingHalf, lat, lng, tags });

const ENTRIES: Kept[] = [
  kept('Onion </text><script>', 'Seongsu', 9, [37.5447, 127.0557], 'bakery', 'coffee'),
  kept('Fritz', 'Seongsu', 7, [37.545, 127.056], 'coffee'),
  kept('Nudake', 'Seongsu', 8, [37.5452, 127.0563], 'dessert'),
  kept('Momos', 'Busan', 9, [35.2, 129.08], 'coffee'),
  kept('Past Lives', '', 10, [null, null], 'film'),
];

/** Gives the page its catalogs, in the browser: the app reads them as it starts. */
function install({ entries, recap }: { entries: CatalogEntry[]; recap: CatalogRecap }): void {
  const catalog = { id: 'c', title: 'Taste', icon: '', category: 'dining', createdBy: 'u' };
  const catalogs: Partial<CatalogsApi> = {
    listCatalogs: () => Promise.resolve([{ ...catalog, entryCount: entries.length }] as never),
    listEntries: (_workspace, { q = '', tag, minRating = 0, hasLocation }) =>
      Promise.resolve({
        entries: entries.filter(
          (one) =>
            `${one.title} ${one.region}`.toLowerCase().includes(q.toLowerCase()) &&
            (tag === undefined || one.tags.includes(tag)) &&
            (one.ratingHalf ?? 0) >= minRating * 2 &&
            (hasLocation !== true || one.lat !== null),
        ),
        nextCursor: null,
      }),
    recap: () => Promise.resolve(recap),
    coverUrl: () => undefined,
  };
  let dev: unknown;
  Object.defineProperty(window, 'fvociDev', {
    get: () => dev,
    set: (made: { backend: { catalogs?: () => Promise<unknown> } }) => {
      made.backend.catalogs = () => Promise.resolve(catalogs);
      dev = made;
    },
  });
}

async function openCatalog(page: Page, region = 'Seongsu'): Promise<void> {
  const blank = { workspaceId: 'w', catalogId: 'c', subtitle: '', oneLiner: '', notes: '' };
  const undated = { experiencedOn: '', placeName: '', formattedAddress: '', countryCode: null };
  const rest = { mapsUrl: '', cover: null, createdBy: 'u', createdAt: 1, updatedAt: 1 };
  const entries = ENTRIES.map((one) => ({
    ...{ ...blank, ...undated, ...rest, ...one, id: one.title },
    region: one.region.replace('Seongsu', region),
  }));
  const recap: CatalogRecap = {
    year: null,
    totalCount: 5,
    placedCount: 4,
    ratedCount: 5,
    photoCount: 0,
    averageRatingHalf: 8.6,
    ratingHistogram: [0, 0, 0, 0, 0, 0, 1, 1, 2, 1],
    monthlyCounts: [1, 0, 2, 0, 0, 0, 2, 0, 0, 0, 0, 0],
    topEntries: entries.slice(0, 1),
    topCountries: [],
    topRegions: [
      { name: region, count: 3 },
      { name: 'Busan', count: 1 },
    ],
    firstDay: '',
    lastDay: '',
  };
  await page.addInitScript(install, { entries, recap });
  await page.goto(`/w/${WORKSPACE}/catalog`);
  await expect(page.getByTestId('catalog-card')).toHaveCount(ENTRIES.length);
  // Folded on a phone.
  const fold = page.getByTestId('catalog-recap').locator('button[aria-expanded]');
  if ((await fold.getAttribute('aria-expanded')) === 'false') await fold.click();
}

const rating = (page: Page, half: number): Locator =>
  page.getByTestId('catalog-recap-rating').nth(half - 1);
/** The bytes of a file saved, by a copy: a browser of another machine gives no path to its own. */
async function saved(download: Download): Promise<Buffer> {
  const copy = test.info().outputPath(download.suggestedFilename());
  await download.saveAs(copy);
  return readFile(copy);
}
/** The name the page gave the file: WebKit writes the spaces of it as `_`. */
const nameOf = (download: Download): string => download.suggestedFilename().replaceAll('_', ' ');

test('the recap and the tags narrow the entries, and let go of them', async ({ page }) => {
  await openCatalog(page);
  const cards = page.getByTestId('catalog-card');
  await rating(page, 9).click();
  await expect(cards).toHaveText([/Onion/, /Momos/, /Past Lives/]);
  await expect(page.getByTestId('catalog-min-rating')).toHaveValue('9');
  await expect(rating(page, 9)).toHaveAttribute('aria-pressed', 'true');

  const region = page.getByTestId('catalog-recap-region').first();
  await region.click();
  await expect(page.getByTestId('catalog-search')).toHaveValue('Seongsu');
  await expect(cards).toHaveText([/Onion/]);
  await rating(page, 9).click();
  await expect(cards).toHaveCount(3);
  await region.click();
  await expect(page.getByTestId('catalog-search')).toHaveValue('');
  await expect(cards).toHaveCount(ENTRIES.length);

  // From the keyboard: the tag pressed keeps its place and the focus.
  const coffee = page.getByRole('button', { name: '#coffee' });
  await coffee.focus();
  await page.keyboard.press('Enter');
  await expect(cards).toHaveText([/Onion/, /Fritz/, /Momos/]);
  await expect(page.getByTestId('catalog-tag-chip')).toHaveText([
    '#coffee',
    '#bakery',
    '#dessert',
    '#film',
  ]);
  await expect(coffee).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(cards).toHaveCount(ENTRIES.length);
});

test('the recap is saved as an SVG of its own, and as a PNG made of it', async ({ page }) => {
  await openCatalog(page);
  // What the page's policy refuses: neither file asks for anything it does not let in.
  const refused = await page.evaluateHandle(() => {
    const seen: string[] = [];
    document.addEventListener('securitypolicyviolation', ({ violatedDirective, blockedURI }) => {
      seen.push(`${violatedDirective} ${blockedURI}`);
    });
    return seen;
  });
  const [svg] = await Promise.all([
    page.waitForEvent('download'),
    page.getByTestId('catalog-recap-svg').click(),
  ]);
  expect(nameOf(svg)).toBe('All catalogs - All time in review.svg');
  const drawing = await page.evaluate(
    (text) => {
      const root = new DOMParser().parseFromString(text, 'image/svg+xml').documentElement;
      const names = Array.from(root.querySelectorAll('*'), (one) => one.localName);
      return { names: [...new Set(names)].sort(), words: root.textContent };
    },
    (await saved(svg)).toString('utf8'),
  );
  expect(drawing.names).toEqual(['line', 'rect', 'svg', 'text', 'title']);
  expect(drawing.words).toContain('Onion </text><script>');

  const [png] = await Promise.all([
    page.waitForEvent('download'),
    page.getByTestId('catalog-recap-png').click(),
  ]);
  expect(nameOf(png)).toBe('All catalogs - All time in review.png');
  const bytes = await saved(png);
  expect(bytes.subarray(1, 4).toString('latin1')).toBe('PNG');
  expect([bytes.readUInt32BE(16), bytes.readUInt32BE(20)]).toEqual([2160, 2700]);
  await expect(page.getByTestId('catalog-recap-said')).toHaveText('Saved as PNG.');
  expect(await refused.jsonValue()).toEqual([]);
});

test('the taste map gathers places in clusters and by region, from the keyboard', async ({
  page,
}) => {
  await openCatalog(page);
  await page.getByTestId('catalog-view-map').click();
  const places = page.getByTestId('catalog-map-place');
  await expect(places).toHaveCount(4);
  await page.getByTestId('catalog-map-mode-pins').focus();
  await page.keyboard.press('Tab');
  await page.keyboard.press('Space');
  await expect(places).toHaveText([/Momos/]);

  await page.getByTestId('catalog-map-cluster').press('Enter');
  const panel = page.getByTestId('catalog-map-cluster-panel');
  await expect(panel).toContainText('3 places · Average 4.0★');
  await expect(panel).toContainText('Best rated: Onion');
  // The focus goes into what was opened: the next stop is the first of its places.
  await page.keyboard.press('Tab');
  await expect(panel.getByRole('button', { name: /Onion/ })).toBeFocused();
  await panel.getByRole('button', { name: /Nudake/ }).press('Enter');
  const chosen = page.getByTestId('catalog-map-chosen');
  await expect(chosen.getByRole('heading')).toHaveText('Nudake');
  await expect(chosen).toBeInViewport();
  // The focus is where the panel was: the next stop is the way back to it.
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('catalog-map-back')).toBeFocused();
  await chosen.getByRole('button', { name: 'Open entry' }).click();
  await expect(page.getByTestId('catalog-entry-title')).toHaveValue('Nudake');
  await page.keyboard.press('Escape');

  await page.getByTestId('catalog-map-region').filter({ hasText: 'Busan' }).click();
  await expect(places).toHaveText([/Momos/]);
  await expect(page.getByTestId('catalog-map-cluster')).toHaveCount(0);
  await page.getByTestId('catalog-map-all-places').click();
  await expect(page.getByTestId('catalog-map-cluster')).toHaveCount(1);
});

test('all of it fits a phone of 390×844, under a finger', async ({ page, isMobile }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openCatalog(page, 'Seongsudong'.repeat(6).slice(0, 60));
  const fits = async (ids: string[]) => {
    for (const id of ids) {
      const box = await page.getByTestId(id).first().boundingBox();
      expect(box, id).not.toBeNull();
      if (!box) continue;
      expect(box.x, id).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width, id).toBeLessThanOrEqual(390);
      if (isMobile) expect(box.height, id).toBeGreaterThanOrEqual(43.5);
    }
    const wide = await page.getByTestId('catalog-page').evaluate((hub) => hub.scrollWidth);
    expect(wide).toBeLessThanOrEqual(390);
  };
  await fits(['catalog-tag-chip', 'catalog-recap-rating', 'catalog-recap-region']);
  await fits(['catalog-recap-svg', 'catalog-recap-png', 'catalog-recap-copy']);
  await page.getByTestId('catalog-view-map').click();
  await page.getByTestId('catalog-map-mode-clusters').click();
  await page.getByTestId('catalog-map-cluster').click();
  await fits(['catalog-map-mode-pins', 'catalog-map-region', 'catalog-map-cluster-entry']);
  await page.getByTestId('catalog-map-cluster-entry').first().click();
  await fits(['catalog-map-back', 'catalog-map-chosen']);
  // The list scrolls by itself: what is too wide for it widens no page.
  const side = page.getByTestId('catalog-map').locator('aside');
  expect(await side.evaluate((one) => one.scrollWidth - one.clientWidth)).toBeLessThanOrEqual(0);
});
