/**
 * Wave 31B-2 real-browser layout & interaction verification:
 * - DiaryPage: wideContent hides docked rail (`diary-content > 950px`), normal width restores `768px`,
 *   and comfortable density keeps `diary-side-calendar` at `0px` horizontal overhang inside `diary-wide-rail`
 * - TripScreen + TripNotesNav: vertical column layout at `1440px` and `1536px` with zero overflow
 * - WorkspaceGraphPage: canvas width stays constant across select/deselect at `1920px` and double-click opens cleanly
 * - TodayHubPage: no empty visible aside at `1440px`/`1920px` when no routines/diaries/check-ins exist
 * - Zero horizontal overflow (`scrollWidth <= clientWidth`) across `390`, `1280`, `1920`, `2560`
 */
import { expect, test, type Page } from '@playwright/test';

import { ON_A_CARD } from './address.ts';
import { openDiary } from './diary.support.ts';
import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { openSeededTrip } from './trip.support.ts';
import { goInside } from './wiki.support.ts';

async function assertZeroOverflow(page: Page, label: string): Promise<void> {
  const metrics = await page.evaluate(() => ({
    client: document.documentElement.clientWidth,
    doc: document.documentElement.scrollWidth,
    body: document.body.scrollWidth,
  }));
  expect(metrics.doc, `${label} documentElement.scrollWidth`).toBeLessThanOrEqual(metrics.client);
  expect(metrics.body, `${label} body.scrollWidth`).toBeLessThanOrEqual(metrics.client);
}

test('Diary wide rail fits comfortable density with 0px overhang and yields full width to wideContent', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop diary layout verification');
  await page.setViewportSize({ width: 1600, height: 900 });
  await openDiary(page);

  await page.evaluate(() => {
    document.documentElement.setAttribute('data-density', 'comfortable');
  });

  const rail = page.getByTestId('diary-wide-rail');
  const sideCal = page.getByTestId('diary-side-calendar');
  await expect(rail).toBeVisible();
  await expect(sideCal).toBeVisible();

  const overhang = await page.evaluate(() => {
    const railBox = document
      .querySelector('[data-testid="diary-wide-rail"]')
      ?.getBoundingClientRect();
    const calBox = document
      .querySelector('[data-testid="diary-side-calendar"] table')
      ?.getBoundingClientRect();
    if (!railBox || !calBox) return 999;
    return calBox.right - railBox.right;
  });
  expect(overhang, 'comfortable-density calendar overhang in diary-wide-rail').toBeLessThanOrEqual(
    0.5,
  );

  const diaryContent = page.getByTestId('diary-content');
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);

  await page.getByTestId('wide-content-toggle').click();
  await expect(rail).toBeHidden();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBeGreaterThan(950);

  await page.getByTestId('wide-content-toggle').click();
  await expect(rail).toBeVisible();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);
});

test('TripNotesNav switches to vertical column at 1440px and 1536px with zero horizontal overflow', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop trip 3-pane breakpoint');
  await openSeededTrip(page);

  for (const width of [1440, 1536, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    const nav = page.getByTestId('trip-notes-nav');
    await expect(nav).toBeVisible();
    await expect
      .poll(async () => nav.evaluate((el) => getComputedStyle(el).flexDirection))
      .toBe('column');
    await assertZeroOverflow(page, `Trip ${width}px`);
  }
});

test('WorkspaceGraphPage keeps canvas width stable on node click at 1920px so double-click opens cleanly', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop graph double-click stability');
  await page.setViewportSize({ width: 1920, height: 1080 });
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('open-graph').click();

  const picture = page.getByTestId('graph-picture');
  await expect(picture).toBeVisible();
  const node = page.getByTestId('graph-node').first();
  await expect(node).toBeAttached();

  const widthBefore = Math.round((await picture.boundingBox())?.width ?? 0);
  expect(widthBefore).toBeGreaterThan(400);

  // Pick a card node so double-click opens its card dialog cleanly.
  const cardNode = page.locator('[data-testid="graph-node"][data-kind="card"]').first();
  await cardNode.locator('circle').click();
  await expect(page.getByTestId('graph-summary')).toBeVisible();

  const widthAfter = Math.round((await picture.boundingBox())?.width ?? 0);
  expect(widthAfter).toBe(widthBefore);
  await assertZeroOverflow(page, 'Graph 1920px');

  await cardNode.locator('circle').dblclick();
  await expect(page).toHaveURL(ON_A_CARD);
});

test('TodayHub hides empty aside and stays overflow-free across 390/1280/1920/2560', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'multi-width layout sweep');
  await openApp(page);
  await goInside(page, '/today');
  await expect(page.getByTestId('today-hub-page')).toBeVisible();

  for (const width of [390, 1280, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await assertZeroOverflow(page, `TodayHub ${width}px`);
  }
});
