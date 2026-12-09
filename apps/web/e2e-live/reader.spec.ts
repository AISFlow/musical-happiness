/**
 * The reader against the real server: a page kept from its address and read from the
 * saved copy (nothing of the page runs), a passage highlighted with a note, a card made
 * of it in one press and its quote copied as Markdown, a feed subscribed to, and the
 * way back from the card to the passage. Then the layout: three panes on a large
 * monitor (1920×1080, 2560×1440), two at 1280×800, and on a phone (390×844, a finger)
 * the list, then the article over it, with a sheet for the feeds and targets of 44px.
 *
 * The pages and the feed come from a site of this test on a loopback port (the live
 * server lets the reader fetch from one: `tools/live-server.ts`), one the system
 * gives it, so that it takes none of the ports the live servers keep.
 */
import { createServer, type Server } from 'node:http';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { clipboardPermissions, engineOf } from '../e2e/keyboard.support.ts';

import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

/** The site of this test, on a port the system gives it: `http://127.0.0.1:{port}`. */
let SITE = '';

function article(name: string): string {
  return `<!doctype html><html><head><title>${name}</title>
<meta property="og:site_name" content="Calm Site"><meta name="author" content="R. Writer">
<script>window.pageRan = true</script></head><body><nav>Menu Home About</nav>
<article><h1>${name}</h1>
<p>Reading slowly is a quiet skill that rewards patience, attention and a warm cup of tea.</p>
<p onclick="window.pageRan = true">A second paragraph holds <strong>the key idea</strong> of
this essay, which is that good notes come from <a href="javascript:window.pageRan=true">care</a>
and from <a href="https://example.com/source">real sources</a>.</p>
<h2>Why it matters</h2>
<p>When we highlight a passage, we choose what to remember later, and a card helps.</p>
<p>${'More calm words for the reader to enjoy. '.repeat(30)}</p>
</article><footer>Footer links</footer></body></html>`;
}

function feed(): string {
  return `<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel>
<title>Calm Feed</title><link>${SITE}/</link><description>Calm things</description>
${[1, 2, 3]
  .map(
    (n) => `<item><title>Calm post ${n}</title><link>${SITE}/posts/${n}</link>
<guid>${SITE}/posts/${n}</guid><description>Post number ${n}.</description>
<pubDate>Tue, 0${n} Dec 2026 09:00:00 GMT</pubDate></item>`,
  )
  .join('\n')}
</channel></rss>`;
}

let site: Server | undefined;

test.beforeAll(async () => {
  site = createServer((request, response) => {
    const path = request.url ?? '/';
    if (path === '/feed.xml') {
      response.writeHead(200, { 'content-type': 'application/rss+xml; charset=utf-8' });
      response.end(feed());
      return;
    }
    const name = /^\/(?:article|posts)\/([\w-]+)$/.exec(path)?.[1];
    if (!name) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    response.end(article(name.replaceAll('-', ' ')));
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

test.afterAll(async () => {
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

async function box(page: Page, testId: string) {
  const found = await page.getByTestId(testId).first().boundingBox();
  if (!found) throw new Error(`${testId} is not shown`);
  return found;
}

/** Chooses the first words of the first paragraph of the article, as a reader would. */
async function choosePassage(page: Page, length: number): Promise<void> {
  await page.getByTestId('reader-body').evaluate((body, chars) => {
    const text = body.querySelector('p')?.firstChild;
    if (!text) throw new Error('no paragraph');
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, chars);
    const selection = document.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
  }, length);
}

async function clipAndRead(page: Page): Promise<string> {
  await page.getByTestId('reader-clip-url').fill(`${SITE}/article/Calm-Reading`);
  await page.getByTestId('reader-clip-submit').click();
  const card = page.getByTestId('reader-card').filter({ hasText: 'Calm Reading' });
  await expect(card).toBeVisible();
  await card.click();
  await expect(page.getByTestId('reader-article-title')).toHaveText('Calm Reading');
  const body = page.getByTestId('reader-body');
  await expect(body).toContainText('Reading slowly is a quiet skill');
  await expect(body).not.toContainText('Menu Home About');
  expect(await body.locator('script, [onclick], a[href^="javascript"]').count()).toBe(0);
  expect(await page.evaluate(() => (window as { pageRan?: boolean }).pageRan)).toBeUndefined();
  await expect(page.getByTestId('reader-snapshot')).toBeVisible();
  await expect(page.getByTestId('reader-original')).toHaveAttribute(
    'href',
    `${SITE}/article/Calm-Reading`,
  );
  const itemId = new URL(page.url()).searchParams.get('item');
  if (!itemId) throw new Error('the article is not in the address');
  return itemId;
}

async function highlightAndCard(page: Page): Promise<void> {
  await choosePassage(page, 'Reading slowly is a quiet skill'.length);
  await page.getByTestId('reader-highlight-open').click();
  await page.getByTestId('reader-highlight-note').fill('Remember to slow down');
  await page.getByTestId('reader-highlight-save').click();
  const highlight = page.getByTestId('reader-highlight');
  await expect(highlight).toHaveCount(1);
  await expect(highlight).toContainText('Remember to slow down');
  await expect(page.getByTestId('reader-body').locator('mark[id^="hl-"]')).toHaveText(
    'Reading slowly is a quiet skill',
  );
  await page.getByTestId('reader-make-card').click();
  await expect(page.getByTestId('reader-make-card')).toHaveText(/card made/i);
  await page.getByTestId('reader-copy-quote').click();
  await expect(page.getByTestId('reader-notice')).toHaveText(/quote copied/i);
  const quote = await page.evaluate(() => navigator.clipboard.readText());
  expect(quote).toBe(
    `> Reading slowly is a quiet skill — [Calm Reading](${SITE}/article/Calm-Reading)`,
  );
}

async function subscribe(page: Page): Promise<void> {
  await page.getByTestId('reader-subscribe').click();
  await page.getByTestId('reader-subscribe-url').fill(`${SITE}/feed.xml`);
  await page.getByTestId('reader-subscribe-submit').click();
  await expect(page.getByTestId('reader-feed').filter({ hasText: 'Calm Feed' })).toBeVisible();
  await expect(page.getByTestId('reader-card')).toHaveCount(3);
  await page.getByTestId('reader-view-inbox').click();
  await expect(page.getByTestId('reader-card')).toHaveCount(4);
}

async function threePanes(page: Page): Promise<void> {
  const rail = await box(page, 'reader-clip-form');
  const list = await box(page, 'reader-search');
  const reading = await box(page, 'reader-article');
  expect(rail.x + rail.width).toBeLessThanOrEqual(list.x);
  expect(list.x + list.width).toBeLessThanOrEqual(reading.x);
  const body = await box(page, 'reader-body');
  expect(body.width).toBeGreaterThanOrEqual(48 * 16);
  expect(body.width).toBeLessThanOrEqual(56 * 16);
}

test('the reader: clip, read, highlight, card, quote, feed, and its panes', async ({
  page,
  baseURL,
  context,
}) => {
  const base = baseURL ?? '';
  const reader = person('reader-29e');
  await register(base, reader);
  const api = await signedIn(base, reader);
  const workspaceId = await sharedWorkspace(api);
  const errors = watchErrors(page);
  // WebKit grants no `clipboard-write`: asked for, it refuses every permission of the call.
  await context.grantPermissions(clipboardPermissions(engineOf(page) ?? 'chromium'), {
    origin: base,
  });

  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto('/');
  await signInOnPage(page, reader);
  await page.goto(`/w/${workspaceId}`);
  await page.getByTestId('open-reader').click();
  await expect(page).toHaveURL(new RegExp(`/w/${workspaceId}/reader$`));
  await expect(page.getByTestId('reader-list-empty')).toBeVisible();

  const itemId = await clipAndRead(page);
  await highlightAndCard(page);
  await subscribe(page);
  await threePanes(page);

  // The way back from the card leads to the passage.
  const cards = await api.get(`/api/v1/w/${workspaceId}/learning/fsrs/cards?sourceKind=reader`);
  const made = (await cards.json()) as Schemas['FsrsCardList'];
  const cardId = made.cards[0]?.id ?? '';
  const jump = (await (
    await api.get(`/api/v1/w/${workspaceId}/learning/fsrs/cards/${cardId}/source`)
  ).json()) as Schemas['FsrsSourceJump'];
  expect(jump.sourceKind).toBe('reader');
  expect(jump.targetId).toBe(itemId);
  // A new load, as a link from elsewhere is: the same address with only a hash would not be one.
  await page.goto('about:blank');
  await page.goto(`${base}/w/${workspaceId}/reader?item=${itemId}#${jump.sectionAnchor ?? ''}`);
  await expect(page.locator(`#${jump.sectionAnchor ?? ''}`)).toBeInViewport();

  await page.setViewportSize({ width: 2560, height: 1440 });
  await threePanes(page);
  const doc = await box(page, 'reader-body');
  const aside = await box(page, 'reader-highlights');
  expect(aside.x).toBeGreaterThanOrEqual(doc.x + doc.width);

  await page.setViewportSize({ width: 1280, height: 800 });
  const rail = await box(page, 'reader-clip-form');
  const list = await box(page, 'reader-search');
  const reading = await box(page, 'reader-article');
  expect(rail.y).toBeLessThan(list.y);
  expect(list.x + list.width).toBeLessThanOrEqual(reading.x);
  await expect(page.getByTestId('reader-feeds-open')).toBeVisible();
  expect(errors).toEqual([]);
  await api.dispose();
});

test('the reader on a phone: the list, then the article, a sheet, and room for a finger', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const reader = person('reader-29e-phone');
  await register(base, reader);
  const api = await signedIn(base, reader);
  const workspaceId = await sharedWorkspace(api);
  const clipped = await api.post(`/api/v1/w/${workspaceId}/reader/clips`, {
    data: { url: `${SITE}/article/Phone-Reading` },
  });
  expect(clipped.status(), await clipped.text()).toBe(201);
  const context = await browser.newContext({
    baseURL: base,
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
    locale: 'en-US',
    timezoneId: 'UTC',
  });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, reader);
  await page.goto(`/w/${workspaceId}/reader`);
  const card = page.getByTestId('reader-card').first();
  await expect(card).toBeVisible();
  await expect(page.getByTestId('reader-article')).toBeHidden();
  for (const testId of ['reader-card', 'reader-feeds-open', 'reader-clip-submit']) {
    expect((await box(page, testId)).height).toBeGreaterThanOrEqual(44);
  }
  await page.getByTestId('reader-feeds-open').tap();
  await expect(page.locator('[data-presentation="sheet"]')).toBeVisible();
  // Failed subscription inside the 390px BottomSheet must show an alert inside the sheet.
  await page.getByTestId('reader-subscribe').tap();
  await page.getByTestId('reader-subscribe-url').fill(`${SITE}/missing`);
  await page.getByTestId('reader-subscribe-submit').tap();
  await expect(
    page.locator('[data-presentation="sheet"]').getByTestId('reader-feeds-problem'),
  ).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('[data-presentation="sheet"]')).toBeHidden();

  await card.tap();
  await expect(page.getByTestId('reader-article-title')).toHaveText('Phone Reading');
  await expect(page.getByTestId('reader-search')).toBeHidden();
  expect((await box(page, 'reader-back')).height).toBeGreaterThanOrEqual(44);
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
  await page.getByTestId('reader-back').tap();
  await expect(page.getByTestId('reader-card').first()).toBeVisible();
  // An article that cannot be read covers the list: the way back is on the first screen.
  await page.goto(`/w/${workspaceId}/reader?item=00000000-0000-7000-8000-00000000dead`);
  const failedBack = page.getByTestId('reader-failed-back');
  await expect(failedBack).toBeInViewport();
  await failedBack.tap();
  await expect(page.getByTestId('reader-card').first()).toBeVisible();
  expect(errors).toEqual([]);
  await context.close();
  await api.dispose();
});
