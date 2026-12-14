/**
 * The taste and place catalogs against the real server (Wave 29G):
 *
 * - The sidebar's "Catalog" opens `/w/{workspaceId}/catalog`, whose page, client and
 *   strings come as chunks of their own: none of them, and no vector map, before.
 * - A catalog is made, and an entry recorded in the drawer with a pasted Google Maps
 *   link (read offline by the server) and a cover photo, which the gallery shows.
 * - The list and the recap show what was recorded; the map view brings MapLibre with it
 *   only then, with a pin for each place and Google and Apple Maps links of the place.
 * - At 390×844, 1280×800, 1920×1080 and 2560×1440 the page fits the width, and the
 *   drawer opens over it, takes the focus and gives it back on Escape.
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { featureOnlyTexts, textsIn, watchScripts } from './feature-words.support.ts';
import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

/** A PNG of one pixel: enough for the server to know it for a photo, and to draw. */
const PIXEL = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

const VIEWPORTS = [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
] as const;

async function json<T>(api: APIRequestContext, method: 'get' | 'post', url: string, data?: object) {
  const answer = method === 'get' ? await api.get(url) : await api.post(url, { data });
  expect(answer.ok(), `${method} ${url}: ${await answer.text()}`).toBe(true);
  return (await answer.json()) as T;
}

/**
 * The person's own space: catalogs are a workspace's, and the organization's workspace
 * is every test's, so each test keeps its catalogs where no other test sees them.
 */
async function ownSpaceOf(api: APIRequestContext): Promise<string> {
  const listed = await json<Schemas['UserWorkspace'][]>(api, 'get', '/api/v1/users/me/workspaces');
  const own = listed.find((one) => one.kind === 'personal');
  if (!own) throw new Error('everybody has a space of their own');
  return own.id;
}

/**
 * What of the catalog page is past the window's edges: the page itself, the document,
 * or anything in it that no scrolling or clipping box of its own holds in (the shelf's
 * chips scroll sideways in theirs). Empty when it all fits.
 */
async function pastTheEdges(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const hub = document.querySelector<HTMLElement>('[data-testid="catalog-page"]');
    if (!hub) return ['no catalog page'];
    const width = window.innerWidth;
    const out: string[] = [];
    const root = document.documentElement;
    if (root.scrollWidth > root.clientWidth + 1) out.push(`document ${String(root.scrollWidth)}`);
    const name = (element: Element) =>
      element.getAttribute('data-testid') ??
      `${element.tagName.toLowerCase()}.${element.className}`;
    const held = (element: Element) => {
      for (let up = element.parentElement; up && up !== hub; up = up.parentElement) {
        if (getComputedStyle(up).overflowX !== 'visible') return true;
      }
      return false;
    };
    for (const element of [hub, ...hub.querySelectorAll('*')]) {
      const box = element.getBoundingClientRect();
      if (box.width === 0 || box.height === 0) continue;
      if ((box.right > width + 1 || box.left < -1) && (element === hub || !held(element))) {
        out.push(
          `${name(element)} ${String(Math.round(box.left))}..${String(Math.round(box.right))}`,
        );
      }
    }
    return out.slice(0, 5);
  });
}

test('catalog: lazy page, an entry with a place and a photo, gallery, list, recap and taste map', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const taster = person('catalog-29g');
  await register(base, taster);
  const api = await signedIn(base, taster);
  const ws = await ownSpaceOf(api);
  const errors = watchErrors(page);
  const fetched: string[] = [];
  page.on('request', (request) => fetched.push(request.url()));
  // A chunk of strings is named by its hash: what loads is read for the catalog's own words.
  const catalogWords = featureOnlyTexts('lib/features/catalog');
  const scripts = watchScripts(page);

  await page.goto('/');
  await signInOnPage(page, taster);
  await page.goto(`/w/${ws}`);
  await expect(page.getByTestId('app-shell')).toBeVisible();
  expect(fetched.filter((url) => /CatalogHub|CatalogPage|maplibre/.test(url))).toEqual([]);
  const onBoard = scripts.length;
  expect(await textsIn(page.request, scripts, catalogWords)).toEqual([]);

  await page.getByTestId('open-catalog').click();
  await expect(page).toHaveURL(new RegExp(`/w/${ws}/catalog$`));
  await expect(page.getByTestId('catalog-first')).toBeVisible();
  expect(fetched.some((url) => url.includes('CatalogPage'))).toBe(true);
  // Its words come with the scripts it loads.
  const opened = scripts.slice(onBoard);
  expect((await textsIn(page.request, opened, catalogWords)).length).toBeGreaterThan(0);

  // A catalog, made in its drawer.
  await page.getByTestId('catalog-first').getByTestId('catalog-new').click();
  const catalogDrawer = page.getByTestId('catalog-drawer');
  await catalogDrawer.getByTestId('catalog-title').fill('Coffee 2026');
  await catalogDrawer.getByTestId('catalog-category').selectOption('cafe_drink');
  await catalogDrawer.getByTestId('catalog-save').click();
  await expect(catalogDrawer).toBeHidden();
  await expect(page.getByTestId('catalog-chip')).toHaveText(/Coffee 2026\s*0/);

  // An entry, its place read from a pasted link, its cover a photo.
  await page.getByTestId('catalog-add-entry').click();
  const drawer = page.getByTestId('catalog-entry-drawer');
  await drawer.getByTestId('catalog-entry-title').fill('Onion Anguk');
  await drawer.getByTestId('catalog-entry-rating').fill('9');
  await drawer.getByTestId('catalog-entry-day').fill('2026-03-04');
  await drawer.getByTestId('catalog-entry-one-liner').fill('Pandoro and a flat white in a hanok');
  await drawer.getByTestId('catalog-entry-tags').fill('#coffee, seoul');
  await drawer
    .getByTestId('catalog-entry-location')
    .fill('https://www.google.com/maps/place/Onion+Anguk/@37.5776,126.9866,17z');
  await drawer
    .getByTestId('catalog-entry-cover')
    .setInputFiles({ name: 'onion.png', mimeType: 'image/png', buffer: PIXEL });
  await expect(drawer.getByTestId('catalog-entry-cover-preview')).toBeVisible();
  await drawer.getByTestId('catalog-entry-save').click();
  await expect(drawer).toBeHidden();

  const card = page.getByTestId('catalog-card');
  await expect(card).toHaveCount(1);
  await expect(card).toContainText('Onion Anguk');
  await expect(card).toContainText('★★★★½');
  await expect(card.locator('img')).toHaveJSProperty('naturalWidth', 1);
  await expect(page.getByTestId('catalog-recap-total')).toHaveText('1');

  // The entry as the server keeps it: on the map, with a counted photo.
  const page1 = await json<Schemas['CatalogEntryPage']>(
    api,
    'get',
    `/api/v1/w/${ws}/catalog-entries`,
  );
  const [kept] = page1.entries;
  expect(kept?.lat).toBeCloseTo(37.5776, 4);
  expect(kept?.cover?.contentType).toBe('image/png');
  expect(kept?.tags).toEqual(['coffee', 'seoul']);

  // Another, through the API, without a place: the filters tell them apart.
  const catalogs = await json<Schemas['Catalog'][]>(api, 'get', `/api/v1/w/${ws}/catalogs`);
  await json(api, 'post', `/api/v1/w/${ws}/catalogs/${catalogs[0]?.id ?? ''}/entries`, {
    title: 'Fritz Coffee',
    ratingHalf: 6,
    experiencedOn: '2025-11-20',
  });
  await page.reload();
  await expect(page.getByTestId('catalog-card')).toHaveCount(2);
  await page.getByTestId('catalog-placed').check();
  await expect(page.getByTestId('catalog-card')).toHaveCount(1);
  await page.getByTestId('catalog-placed').uncheck();
  await page.getByTestId('catalog-min-rating').selectOption('8');
  await expect(page.getByTestId('catalog-card')).toHaveText([/Onion Anguk/]);
  await page.getByTestId('catalog-clear').click();
  await page.getByTestId('catalog-search').fill('fritz');
  await expect(page.getByTestId('catalog-card')).toHaveText([/Fritz Coffee/]);
  await page.getByTestId('catalog-clear').click();

  await page.getByTestId('catalog-view-list').click();
  await expect(page.getByTestId('catalog-row')).toHaveCount(2);

  // The map, and MapLibre with it, only now.
  expect(fetched.some((url) => url.includes('maplibre'))).toBe(false);
  await page.getByTestId('catalog-view-map').click();
  const map = page.getByTestId('catalog-map');
  await expect(map.getByTestId('vector-map')).toHaveAttribute('data-ready', 'true', {
    timeout: 20_000,
  });
  await expect(map.getByTestId('catalog-map-pin')).toHaveCount(1);
  await map.getByTestId('catalog-map-place').first().click();
  const chosen = map.getByTestId('catalog-map-chosen');
  await expect(chosen).toContainText('Onion Anguk');
  await expect(chosen.getByTestId('catalog-map-google')).toHaveAttribute(
    'href',
    'https://www.google.com/maps/search/?api=1&query=37.5776%2C126.9866',
  );
  await expect(chosen.getByTestId('catalog-map-apple')).toHaveAttribute(
    'href',
    /^https:\/\/maps\.apple\.com\/\?ll=37\.5776%2C126\.9866&q=/,
  );
  const outside = fetched.filter((url) => !url.startsWith(base) && /^https?:/.test(url));
  expect(outside, 'nothing is asked of anybody else').toEqual([]);
  expect(errors).toEqual([]);
  await api.dispose();
});

test('catalog: fits 390×844, 1280×800, 1920×1080 and 2560×1440, its drawer modal', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const taster = person('catalog-29g-sizes');
  await register(base, taster);
  const api = await signedIn(base, taster);
  const ws = await ownSpaceOf(api);
  const made = await json<Schemas['Catalog']>(api, 'post', `/api/v1/w/${ws}/catalogs`, {
    title: 'Films',
    category: 'film',
  });
  for (const [index, title] of ['Past Lives', 'Perfect Days', 'Decision to Leave'].entries()) {
    const entry = await json<Schemas['CatalogEntry']>(
      api,
      'post',
      `/api/v1/w/${ws}/catalogs/${made.id}/entries`,
      {
        title,
        ratingHalf: 10 - index,
        oneLiner: 'A film to see twice, and then once more with somebody you love.',
        experiencedOn: `2026-0${String(index + 1)}-10`,
        locationText: `37.5${String(index)}, 127.0${String(index)}`,
        placeName: 'CGV Yongsan',
      },
    );
    const cover = await api.put(`/api/v1/w/${ws}/catalogs/${made.id}/entries/${entry.id}/cover`, {
      data: PIXEL,
      headers: { 'content-type': 'image/png' },
    });
    expect(cover.ok(), await cover.text()).toBe(true);
  }
  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, taster);

  for (const viewport of VIEWPORTS) {
    const at = `${String(viewport.width)}×${String(viewport.height)}`;
    await page.setViewportSize(viewport);
    await page.goto(`/w/${ws}/catalog`);
    await expect(page.getByTestId('catalog-card'), at).toHaveCount(3);
    expect(await pastTheEdges(page), `${at}: gallery fits`).toEqual([]);
    if (viewport.width === 390) {
      for (const id of ['catalog-search', 'catalog-tag']) {
        const box = await page.getByTestId(id).boundingBox();
        expect(box?.height ?? 0, `${at}: ${id} touch height >= 44px`).toBeGreaterThanOrEqual(43.5);
      }
    }
    await expect(page.getByTestId('catalog-recap'), at).toBeVisible();

    const add = page.getByTestId('catalog-add-entry');
    await add.click();
    const drawer = page.getByTestId('catalog-entry-drawer');
    await expect(drawer, at).toBeVisible();
    await expect(drawer.getByTestId('catalog-entry-title'), at).toBeInViewport();
    await page.keyboard.press('Tab');
    expect(
      await drawer.evaluate((element) => element.contains(document.activeElement)),
      `${at}: the focus stays in the drawer`,
    ).toBe(true);
    await page.keyboard.press('Escape');
    await expect(drawer, at).toBeHidden();
    await expect(add, `${at}: the focus goes back`).toBeFocused();

    await page.getByTestId('catalog-view-list').click();
    await expect(page.getByTestId('catalog-row'), at).toHaveCount(3);
    expect(await pastTheEdges(page), `${at}: list fits`).toEqual([]);
    await page.getByTestId('catalog-view-map').click();
    await expect(page.getByTestId('catalog-map').getByTestId('vector-map'), at).toHaveAttribute(
      'data-ready',
      'true',
      { timeout: 20_000 },
    );
    await expect(page.getByTestId('catalog-map-place'), at).toHaveCount(3);
    expect(await pastTheEdges(page), `${at}: map fits`).toEqual([]);
    await page.getByTestId('catalog-view-gallery').click();
  }
  expect(errors).toEqual([]);
  await api.dispose();
});
