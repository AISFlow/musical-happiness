/**
 * The vector map drawn for real on a phone, from the basemap the server's tests keep
 * (`crates/server/tests/fixtures/geo-basemap`): over the timeline of a trip it is as low as it
 * gets, its buttons stay in one row, and neither a fit nor a stop picked leaves a pin under them:
 * nor does a map that had loaded before its pane was shown.
 */
import { existsSync, readFileSync } from 'node:fs';

import { expect, test, type Page } from '@playwright/test';

import { openApp } from './shell.support.ts';
import { openSeededTrip, overflowOf } from './trip.support.ts';

const BASEMAP = new URL('../../../crates/server/tests/fixtures/geo-basemap/', import.meta.url);

/** Answers for the server's basemap, which the preview does not have, by ranges as it does. */
async function withBasemap(page: Page): Promise<void> {
  await page.route('**/api/geo/**', async (route) => {
    const path = new URL(route.request().url()).pathname.split('/api/geo/')[1] ?? '';
    const files = [path, path.replace('tiles/', '')].map(
      (name) => new URL(decodeURIComponent(name), BASEMAP),
    );
    const file = files.find((each) => existsSync(each));
    if (!file) return route.fulfill({ status: 404 });
    const all = readFileSync(file);
    const range = /bytes=(\d+)-(\d+)/.exec((await route.request().headerValue('range')) ?? '');
    if (!range) return route.fulfill({ status: 200, body: all });
    const [from, to] = [Number(range[1]), Math.min(Number(range[2]), all.length - 1)];
    await route.fulfill({
      status: 206,
      body: all.subarray(from, to + 1),
      headers: { 'content-range': `bytes ${String(from)}-${String(to)}/${String(all.length)}` },
    });
  });
}

/**
 * How far the middle of each pin of `which` is from what hides it, at the least: the top of the
 * map and the buttons at its foot.
 */
const clearOf = (page: Page, which: string): Promise<number> =>
  page.getByTestId('vector-map').evaluate((map, selector) => {
    const top = map.getBoundingClientRect().top;
    const foot = map.querySelector('.vm-tools')?.getBoundingClientRect().top ?? NaN;
    const middles = [...map.querySelectorAll(selector)].map((pin) => {
      const box = pin.getBoundingClientRect();
      return box.top + box.height / 2;
    });
    return middles.length === 0
      ? NaN
      : Math.round(Math.min(...middles.map((y) => Math.min(y - top, foot - y))));
  }, which);

/** For how many frames the pins have not moved when they are at rest. */
const STILL = 6;

/**
 * Where each pin is drawn, once they have stood there for `frames` frames. A wheel is followed
 * by a glide of the map, which draws them elsewhere with every frame; `STILL` frames are longer
 * than the map takes to tell a wheel from a trackpad (40 ms), which is how long a wheel just
 * turned leaves them where they were.
 */
const pinsAt = (page: Page, frames = 0): Promise<string> =>
  page.getByTestId('vector-map').evaluate(async (map, wanted) => {
    const places = (): string =>
      [...map.querySelectorAll('.vm-pin')]
        .map((pin) => pin.getBoundingClientRect())
        .map(({ left, top }) => `${String(left)},${String(top)}`)
        .join(' ');
    let [last, still] = [places(), 0];
    while (still < wanted) {
      await new Promise(requestAnimationFrame);
      const now = places();
      still = now === last ? still + 1 : 0;
      last = now;
    }
    return last;
  }, frames);

/** The seeded trip on a phone of this size, on its notes: the map is in the page, its pane not shown. */
async function openTripOnPhone(page: Page, width: number, height: number): Promise<void> {
  await page.setViewportSize({ width, height });
  await openApp(page);
  await page.evaluate(() => {
    const { backend } = (window as unknown as { fvociDev: { backend: object } }).fvociDev;
    const basemap = { basePath: '/api/geo', available: true };
    Object.assign(backend, { mapBasemap: () => Promise.resolve(basemap) });
  });
  await openSeededTrip(page, '', { opened: true });
}

test.beforeEach(({ page: _page }, info) => {
  test.skip(info.project.name !== 'mobile', 'the low map is a phone’s');
});

test('on a phone no pin is left under the buttons of the map', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await withBasemap(page);
  for (const [width, height] of [
    [320, 660],
    [390, 664],
  ] as const) {
    await openTripOnPhone(page, width, height);
    await page.getByRole('tab', { name: 'Map' }).click();
    const map = page.getByTestId('vector-map');
    await expect(map.locator('canvas')).toBeVisible();
    // Loaded, which on a busy machine takes its time; then fitted at once.
    await expect(map).toHaveAttribute('data-ready', 'true', { timeout: 20_000 });
    await expect.poll(() => clearOf(page, '.vm-pin')).toBeGreaterThanOrEqual(20);

    // One row of buttons to touch, and the names of the map's makers under it.
    const row = await map.locator('.vm-tools').boundingBox();
    const makers = await map.getByTestId('vector-map-attribution').boundingBox();
    if (!row || !makers) throw new Error('neither is laid out');
    expect(row.height).toBeLessThan(60);
    expect(makers.y).toBeGreaterThanOrEqual(row.y + 44);

    // A stop picked where the map was moved to another place comes to where it is seen.
    const stops = page.getByTestId('trip-timeline-stop');
    await expect(stops).toHaveCount(3);
    for (const at of [0, 1, 2]) {
      // From where the last move left them: the wheel has moved them once they are elsewhere.
      const before = await pinsAt(page, STILL);
      await map.locator('.vm-canvas').evaluate((canvas) => {
        const box = canvas.getBoundingClientRect();
        const [clientX, clientY] = [box.left + 20, box.top + 20];
        const wheel = { clientX, clientY, deltaY: -900, bubbles: true, cancelable: true };
        canvas.querySelector('canvas')?.dispatchEvent(new WheelEvent('wheel', wheel));
      });
      await expect.poll(() => pinsAt(page)).not.toBe(before);
      await expect.poll(() => clearOf(page, '.vm-pin')).toBeLessThan(20);
      await pinsAt(page, STILL);
      await stops.nth(at).click();
      await expect.poll(() => clearOf(page, '.vm-pin[data-selected]')).toBeGreaterThanOrEqual(20);
    }
    await page.getByTestId('vector-map-fit').click();
    await expect.poll(() => clearOf(page, '.vm-pin')).toBeGreaterThanOrEqual(20);
    expect(await overflowOf(page)).toBe(0);
  }
  expect(errors).toEqual([]);
});

test('a map that loaded before its pane was shown is fitted when the pane comes', async ({
  page,
}) => {
  await withBasemap(page);
  await openTripOnPhone(page, 320, 660);
  const map = page.getByTestId('vector-map');
  // In a pane not shown the map has no size, and the engine draws one of no size 400 by 300:
  // fitted to that, its pins would be out of sight in the pane, 176 px high.
  await expect(map).toHaveAttribute('data-ready', 'true', { timeout: 20_000 });
  await expect(map).toBeHidden();
  await page.getByRole('tab', { name: 'Map' }).click();
  await expect(map).toBeVisible();
  await expect.poll(() => clearOf(page, '.vm-pin')).toBeGreaterThanOrEqual(20);
});
