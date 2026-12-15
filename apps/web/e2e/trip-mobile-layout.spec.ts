/**
 * Regression test for Trip mobile (`390x844`) horizontal CSS grid overflow:
 * ensures `.trip-stage` and `.note-pane` never expand wider than the viewport
 * when rendering a day note with places, route legs, collaborative editor, and
 * comment composer, and that key controls stay within `right <= 390.5`.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { openSeededTrip, overflowOf } from './trip.support.ts';

const VIEWPORT = { width: 390, height: 844 } as const;
const RIGHT_LIMIT = VIEWPORT.width + 0.5;

test.use({ viewport: VIEWPORT, timezoneId: 'Asia/Seoul', locale: 'ko-KR' });

test.beforeEach(({ page: _page }, testInfo) => {
  test.skip(
    testInfo.project.name !== 'mobile',
    '390x844 mobile horizontal-overflow regression runs on the mobile project',
  );
});

async function assertNoHorizontalOverflow(locator: Locator, label: string): Promise<void> {
  await expect(locator, `${label} visible`).toBeVisible();
  const metrics = await locator.evaluate((el) => ({
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  expect(
    metrics.scrollWidth,
    `${label} scrollWidth (${String(metrics.scrollWidth)}) <= clientWidth (${String(metrics.clientWidth)})`,
  ).toBeLessThanOrEqual(metrics.clientWidth);
}

async function assertWithinViewportWidth(page: Page, testId: string): Promise<void> {
  const locator = page.getByTestId(testId);
  await expect(locator, `${testId} visible`).toBeVisible();
  await locator.scrollIntoViewIfNeeded();
  const box = await locator.boundingBox();
  expect(box, `${testId} boundingBox`).not.toBeNull();
  if (!box) return;
  expect(box.width, `${testId} width > 0`).toBeGreaterThan(0);
  expect(box.x, `${testId} left >= -0.5`).toBeGreaterThanOrEqual(-0.5);
  expect(
    box.x + box.width,
    `${testId} right (${String(Math.round((box.x + box.width) * 10) / 10)}) <= ${String(RIGHT_LIMIT)}`,
  ).toBeLessThanOrEqual(RIGHT_LIMIT);
}

test('390x844 trip day note, header controls, route legs, editor, and comments fit without horizontal overflow', async ({
  page,
}) => {
  await openSeededTrip(page);

  await expect(page.getByTestId('trip-note-body')).toHaveAttribute('data-editor', 'ready', {
    timeout: 15_000,
  });
  await expect(page.getByTestId('comment-send')).toBeVisible();

  expect(await overflowOf(page)).toBeLessThanOrEqual(0);
  await assertNoHorizontalOverflow(page.getByTestId('trip-stage'), 'trip-stage (notes)');
  await assertNoHorizontalOverflow(page.getByTestId('trip-note'), 'trip-note');

  for (const testId of [
    'trip-note-title',
    'trip-note-day',
    'trip-note-delete',
    'trip-note-route',
    'body-mode-source',
    'comment-send',
  ]) {
    await assertWithinViewportWidth(page, testId);
  }

  for (const tab of ['map', 'money'] as const) {
    await page.getByTestId(`trip-tab-${tab}`).click();
    await expect(page.getByTestId(`trip-tab-${tab}`)).toHaveAttribute('aria-selected', 'true');
    expect(await overflowOf(page)).toBeLessThanOrEqual(0);
    await assertNoHorizontalOverflow(page.getByTestId('trip-stage'), `trip-stage (${tab})`);
  }
});
