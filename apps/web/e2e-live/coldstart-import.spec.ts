/**
 * The cold start against the real server: a reader filled from an OPML file and a
 * browser's bookmarks without a page being fetched, a bookmark's page fetched only when
 * asked for and read after what the export noted of it; then a catalog filled from
 * Google Takeout's saved places, read offline, each place on the map once.
 *
 * The pages come from a site of this test on a loopback port (the live server lets the
 * reader fetch from one: `tools/live-server.ts`), one the system gives it.
 */
import { createServer, type Server } from 'node:http';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

let SITE = '';
let site: Server | undefined;
/** The paths the site was asked for, in order. */
const asked: string[] = [];
/** The one page of the site: the bookmark's. */
const ARTICLE_PATH = '/article/slow-reading';
const ARTICLE =
  '<!doctype html><html><head><title>Slow reading</title></head><body><article>' +
  `<h1>Slow reading</h1><p>${'A page kept to read offline, long enough to be its article. '.repeat(12)}</p>` +
  '</article></body></html>';

test.beforeAll(async () => {
  site = createServer((request, response) => {
    const path = request.url ?? '/';
    asked.push(path);
    // One page, written whole: nothing of the request is written back into it.
    if (path !== ARTICLE_PATH) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    response.end(ARTICLE);
  });
  const listening = site;
  await new Promise<void>((resolve, reject) => {
    listening.once('error', reject);
    listening.listen(0, '127.0.0.1', () => {
      resolve();
    });
  });
  const address = listening.address();
  if (address === null || typeof address === 'string') throw new Error('the site has no port');
  SITE = `http://127.0.0.1:${address.port}`;
});

/** The person of the test and the workspace it imports into, to take away what it made. */
let made: { api: APIRequestContext; workspaceId: string } | undefined;

/**
 * Takes away what the imports made: the reader's test (`reader.spec.ts`) shares this
 * server's shared workspace and starts from an empty list.
 */
async function takeAway(api: APIRequestContext, workspaceId: string): Promise<void> {
  const at = `/api/v1/w/${workspaceId}`;
  for (const view of ['inbox', 'archive']) {
    const listed = await api.get(`${at}/reader/items?view=${view}&limit=100`);
    const page = (await listed.json()) as Schemas['ReaderItemPage'];
    for (const item of page.items.filter((one) => one.url.startsWith(SITE))) {
      await api.delete(`${at}/reader/items/${item.id}`);
    }
  }
  const feeds = (await (await api.get(`${at}/reader/feeds`)).json()) as Schemas['ReaderFeedList'];
  for (const feed of feeds.feeds.filter((one) => one.feedUrl.startsWith(SITE))) {
    await api.delete(`${at}/reader/feeds/${feed.id}`);
  }
  const catalogs = (await (await api.get(`${at}/catalogs`)).json()) as Schemas['Catalog'][];
  for (const catalog of catalogs.filter((one) => one.title === 'Saved Places')) {
    await api.delete(`${at}/catalogs/${catalog.id}`);
  }
}

test.afterAll(async () => {
  if (made) await takeAway(made.api, made.workspaceId);
  await new Promise<void>((resolve) => {
    if (site)
      site.close(() => {
        resolve();
      });
    else resolve();
  });
});

async function sharedWorkspace(api: APIRequestContext): Promise<string> {
  const answer = await api.get('/api/v1/users/me/workspaces');
  expect(answer.ok()).toBe(true);
  const workspaces = (await answer.json()) as Schemas['UserWorkspace'][];
  const shared = workspaces.find((one) => one.kind === 'shared');
  if (!shared) throw new Error('no shared workspace');
  return shared.id;
}

const TAKEOUT = JSON.stringify({
  type: 'FeatureCollection',
  features: [
    {
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [126.978, 37.5665] },
      properties: {
        google_maps_url: 'http://maps.google.com/?cid=1',
        location: { name: 'Seoul City Hall', address: '110 Sejong-daero', country_code: 'KR' },
      },
    },
    {
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [139.7671, 35.6812] },
      properties: { location: { name: 'Tokyo Station' } },
    },
  ],
});

test('a cold start: feeds, bookmarks and saved places imported, nothing fetched unasked', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const someone = person('coldstart-29u');
  await register(base, someone);
  const api = await signedIn(base, someone);
  const workspaceId = await sharedWorkspace(api);
  made = { api, workspaceId };
  const errors = watchErrors(page);

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await signInOnPage(page, someone);
  await page.goto(`/w/${workspaceId}`);
  await page.getByTestId('open-reader').click();
  await expect(page.getByTestId('reader-list-empty')).toBeVisible();

  // Feeds of an OPML file: subscribed to, none read; one the reader never fetches skipped
  // (this server lets the reader reach private addresses, for the site of this test).
  await page.getByTestId('reader-import-open').click();
  const opml = `<?xml version="1.0"?><opml version="2.0"><body><outline text="Tech">
    <outline type="rss" text="Calm" xmlUrl="${SITE}/feed.xml"/>
    <outline type="rss" text="Files" xmlUrl="ftp://feeds.example.org/rss"/>
  </outline></body></opml>`;
  await page.getByTestId('reader-import-opml').setInputFiles({
    name: 'feedly.opml',
    mimeType: 'text/x-opml',
    buffer: Buffer.from(opml),
  });
  await expect(page.getByTestId('reader-import-result')).toHaveText(
    '1 added, 0 already here, 1 skipped.',
  );
  await expect(page.getByTestId('reader-import-warnings')).toContainText(
    'ftp://feeds.example.org/rss',
  );

  // Bookmarks of a browser: kept as articles, their pages not fetched.
  const bookmarks = `<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>
    <DT><H3>Read Later</H3><DL><p>
      <DT><A HREF="${SITE}${ARTICLE_PATH}" ADD_DATE="1700000000">Slow reading</A>
      <DD>Why I kept it
    </DL><p></DL>`;
  await page.getByTestId('reader-import-bookmarks').setInputFiles({
    name: 'bookmarks.html',
    mimeType: 'text/html',
    buffer: Buffer.from(bookmarks),
  });
  await expect(page.getByTestId('reader-import-result')).toHaveText(
    '1 added, 0 already here, 0 skipped.',
  );
  await page.keyboard.press('Escape');
  expect(asked, 'an import fetches nothing').toEqual([]);

  // The bookmark's page, fetched when asked for, after what the export noted.
  await page.getByTestId('reader-view-inbox').click();
  await page.getByText('Slow reading').first().click();
  await expect(page.getByTestId('reader-snapshot-pending')).toBeVisible();
  await expect(page.getByTestId('reader-body')).toContainText('Why I kept it');
  await page.getByTestId('reader-snapshot-fetch').click();
  await expect(page.getByTestId('reader-snapshot-pending')).toBeHidden();
  await expect(page.getByTestId('reader-body')).toContainText('A page kept to read offline');
  await expect(page.getByTestId('reader-body')).toContainText('Why I kept it');
  expect(asked).toEqual([ARTICLE_PATH]);

  // Saved places of Google Maps: a catalog named after the file, on the map, read offline.
  const fetched: string[] = [];
  page.on('request', (request) => fetched.push(request.url()));
  await page.goto(`/w/${workspaceId}/catalog`);
  await page.getByTestId('catalog-import-open').click();
  const drawer = page.getByTestId('catalog-import');
  await drawer.getByTestId('catalog-import-files').setInputFiles({
    name: 'Saved Places.json',
    mimeType: 'application/json',
    buffer: Buffer.from(TAKEOUT),
  });
  await drawer.getByTestId('catalog-import-submit').click();
  await expect(drawer.getByTestId('catalog-import-outcomes')).toContainText(
    'Saved Places: 2 added (2 on the map)',
  );
  await drawer.getByTestId('catalog-import-submit').click();
  await expect(drawer.getByTestId('catalog-import-outcomes')).toContainText('2 already there');
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('catalog-chip').filter({ hasText: 'Saved Places' })).toHaveText(
    /Saved Places\s*2/,
  );
  expect(fetched.filter((url) => /maps\.google|googleapis/.test(url))).toEqual([]);
  expect(errors).toEqual([]);
});
