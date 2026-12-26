/**
 * A build newer than the tab's, as the reader meets it (`chunk-reload.svelte.ts`):
 * the server reports another version in `static/version.json`, and the chunks
 * the tab would ask for are gone. The page is loaded anew once for a version,
 * and never again for the same one, whatever goes on failing. A step under it
 * is written as any other, so the page loaded anew keeps the history's state.
 */
import { expect, test, type Page } from '@playwright/test';

import { ON_A_CARD } from './address.ts';
import { card, dialog } from './kanban.support.ts';
import {
  FIRST_BOARD,
  openApp,
  READ_ONLY_BOARD,
  searchFromSidebar,
  searchPlace,
  showSidebar,
  sidebar,
} from './shell.support.ts';

const NEWER = 'fedcba9876543210';
/** A chunk the tab asks for when the reader opens the search, and not before. */
const SEARCH_CHUNK = /\/static\/SearchDialogBody-\w+\.js$/;
const banner = (page: Page) => page.getByTestId('new-version-banner');
const fallback = (page: Page) => page.getByTestId('lazy-dialog-fallback');

/** The addresses the tab asked the server a page for, in order. */
function pagesAsked(page: Page): string[] {
  const asked: string[] = [];
  page.on('request', (request) => {
    if (request.isNavigationRequest() && request.frame() === page.mainFrame()) {
      asked.push(new URL(request.url()).pathname);
    }
  });
  return asked;
}

/**
 * Does `step`, after which the page is loaded anew, and waits for the board of the page that
 * comes. The page left behind shows its board until then, and is gone under whoever acts on it.
 */
async function loadedAnewBy(page: Page, step: () => Promise<void>): Promise<void> {
  const next = page.waitForEvent('domcontentloaded');
  await step();
  await next;
  await expect(page.getByTestId('board-page')).toBeVisible();
}

async function serverReports(page: Page, version: string): Promise<void> {
  await page.route(/\/static\/version\.json$/, (route) => route.fulfill({ json: { version } }));
}

test('the build writes the version of the page it serves', async ({ page, request }) => {
  await page.goto('/');
  const entry = await page.locator('script[type="module"][src]').getAttribute('src');
  const response = await request.get('/static/version.json');
  expect(response.headers()['cache-control']).toBe('no-cache');
  const version = /^\/static\/index-(\w+)\.js$/.exec(entry ?? '')?.[1];
  expect(version, `the entry script ${entry ?? 'none'}`).toMatch(/^\w+$/);
  expect(await response.json()).toStrictEqual({ version });
});

async function openSearch(page: Page): Promise<void> {
  await showSidebar(page);
  await sidebar(page).getByTestId('sidebar-open-search').click();
}

test('a chunk that is gone under a newer build: the page is loaded anew once, and has it', async ({
  page,
}) => {
  const asked = pagesAsked(page);
  await serverReports(page, NEWER);
  await page.route(SEARCH_CHUNK, (route) =>
    asked.length < 2 ? route.fulfill({ status: 404, body: 'not found' }) : route.continue(),
  );
  await openApp(page);
  await loadedAnewBy(page, () => openSearch(page));
  expect(asked).toHaveLength(2);
  expect(await page.evaluate(() => sessionStorage.getItem('fvoci:reloaded-for'))).toBe(NEWER);

  await openSearch(page);
  await expect(page.getByTestId('search-field')).toBeVisible();
  expect(asked).toHaveLength(2);
});

test('a chunk still gone after that: the reader is told, and nothing is loaded anew again', async ({
  page,
}) => {
  const asked = pagesAsked(page);
  await serverReports(page, NEWER);
  await page.route(SEARCH_CHUNK, (route) => route.fulfill({ status: 404, body: 'not found' }));
  await openApp(page);
  await loadedAnewBy(page, () => openSearch(page));
  expect(asked).toHaveLength(2);

  // The page came back on the build it had, and the chunk fails as before.
  for (const attempt of [1, 2]) {
    await openSearch(page);
    await expect(fallback(page), `attempt ${attempt}`).toContainText(
      'A new version of FVOCI is available.',
    );
    await expect(banner(page)).toBeVisible();
    await fallback(page).getByRole('button', { name: 'Close' }).click();
    await expect(fallback(page)).toBeHidden();
  }
  expect(asked).toHaveLength(2);
});

test('a newer build seen while the tab is open: the next step goes through the server, once', async ({
  page,
}) => {
  await page.clock.install();
  const asked = pagesAsked(page);
  await serverReports(page, NEWER);
  await openApp(page);
  await expect(banner(page)).toBeHidden();

  // The tab asks every minute while it is visible.
  await page.clock.fastForward(60_000);
  await expect(banner(page)).toBeVisible();
  // The step shows in the page first, and then the page is loaded anew on it.
  await loadedAnewBy(page, () => card(page, 'Design the screens').click());
  expect(asked).toHaveLength(2);
  expect(asked[1]).toMatch(ON_A_CARD);
  await expect(dialog(page)).toBeVisible();

  // The server gave the build the tab had: told again, the step after stays in the page.
  await page.clock.fastForward(60_000);
  await expect(banner(page)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await card(page, 'Write the help pages').click();
  await expect(dialog(page)).toBeVisible();
  expect(asked).toHaveLength(2);
});

test('a card opened under a newer build closes onto its filtered board, and Back leaves the board', async ({
  page,
}) => {
  await page.clock.install();
  const asked = pagesAsked(page);
  await serverReports(page, NEWER);
  await openApp(page);
  const onBoard = page.url();
  const cards = page.locator('[data-card]');
  await page.getByTestId('view-header').locator('[data-tool="search"]').click();
  const search = page.getByTestId('view-search').locator('input');
  await search.fill('Design the screens');
  await expect(cards).toHaveCount(1);
  await page.clock.fastForward(60_000);
  await expect(banner(page)).toBeVisible();

  await loadedAnewBy(page, () => card(page, 'Design the screens').click());
  expect(asked).toHaveLength(2);
  expect(asked[1]).toMatch(ON_A_CARD);
  await expect(dialog(page)).toBeVisible();
  // The page loaded anew has the board behind the card as it was left.
  await expect(search).toHaveValue('Design the screens');
  await expect(cards).toHaveCount(1);

  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await expect(page).toHaveURL(onBoard);
  await expect(search).toHaveValue('Design the screens');
  await expect(cards).toHaveCount(1);
  // The card's entry was stepped off, not replaced by a second one of the board.
  await page.goBack();
  await expect(page).not.toHaveURL(onBoard);
  expect(asked).toHaveLength(2);
});

test('under a newer build a step from the open search takes the place of its entry: back leaves by it', async ({
  page,
}) => {
  await page.clock.install();
  const asked = pagesAsked(page);
  await serverReports(page, NEWER);
  await openApp(page);
  const first = page.url();
  await page.clock.fastForward(60_000);
  await expect(banner(page)).toBeVisible();

  await searchFromSidebar(page, 'Study');
  await loadedAnewBy(page, () => searchPlace(page, 'jumps', READ_ONLY_BOARD).click());
  expect(asked).toHaveLength(2);
  await expect(page).toHaveTitle(`${READ_ONLY_BOARD} — FVOCI`);

  await page.goBack();
  await expect(page).toHaveURL(first);
  await expect(page).toHaveTitle(`${FIRST_BOARD} — FVOCI`);
});
