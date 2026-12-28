/**
 * What a traveler has at hand on the way, on the in-memory backend: a stop chosen in the
 * timeline or on the map is chosen on both, on a phone with the map still in view; a day of
 * the spending strip shows that day's expenses; and the passport, printed by itself, and
 * saved as a file that asks for nothing and runs nothing.
 */
import { readFile } from 'node:fs/promises';

import { expect, test } from '@playwright/test';

import { openSeededTrip, overflowOf } from './trip.support.ts';

test.use({ timezoneId: 'Asia/Seoul', locale: 'en-US' });

test.describe('on a phone', () => {
  // What Safari's bars leave of an iPhone's 844: the map must leave room for the stops.
  test.use({ viewport: { width: 390, height: 664 }, hasTouch: true, isMobile: true });

  test('a stop is chosen on the timeline and the map at once, the map still in view', async ({
    page,
  }) => {
    await openSeededTrip(page, '?tab=map');
    await page.getByTestId('trip-map-whole').click();
    const stops = page.getByTestId('trip-timeline-stop');
    const pins = page.getByTestId('trip-map-pin');
    await expect(stops).toHaveCount(4);
    const [map, stage] = await Promise.all(
      ['trip-map-pane', 'trip-stage'].map((id) => page.getByTestId(id).boundingBox()),
    );
    expect(map?.height).toBeLessThan((stage?.height ?? 0) * 0.6);
    await stops.last().click();
    await expect(pins.last()).toHaveAttribute('aria-pressed', 'true');
    // The last pin, off the map once it is zoomed, is brought back as its stop is chosen.
    await stops.last().click();
    for (let step = 0; step < 6; step += 1) await page.getByLabel('Zoom in').click();
    await expect(pins.last()).not.toBeInViewport();
    await stops.last().click();
    await expect(pins.last()).toBeInViewport();
    await expect(page.getByTestId('trip-map')).toBeInViewport({ ratio: 0.9 });
    // A pin chosen: its stop is brought from under the map, and says where it is.
    await page.getByTestId('trip-map-fit').click();
    await pins.first().click();
    await expect(stops.first()).toHaveAttribute('aria-pressed', 'true');
    const under = async (): Promise<boolean> => {
      const map = await page.getByTestId('trip-map-pane').boundingBox();
      const stop = await stops.first().boundingBox();
      return Boolean(map && stop && stop.y >= map.y + map.height - 1);
    };
    await expect.poll(under).toBe(true);
    await expect(page.getByTestId('trip-timeline-where')).toBeInViewport();
    expect(await overflowOf(page)).toBeLessThanOrEqual(0);
  });

  test('a day of the spending strip brings its expenses into view', async ({ page }) => {
    await openSeededTrip(page, '?tab=money');
    await expect(page.getByTestId('trip-expense')).toHaveCount(2);
    await page.getByTestId('trip-pace-day').first().getByRole('button').click();
    await expect(page.getByTestId('trip-expense')).toHaveCount(1);
    await expect(page.getByTestId('trip-expense')).toBeInViewport();
    expect(await overflowOf(page)).toBeLessThanOrEqual(0);
  });
});

test('the passport prints its page alone, and is saved as a file that needs no connection', async ({
  page,
  context,
}, testInfo) => {
  await openSeededTrip(page);
  await page.getByTestId('trip-passport-open').click();
  const preview = page.getByTestId('trip-passport-preview');
  await expect(preview.contentFrame().getByText('Example Inn').first()).toBeVisible();
  await preview.evaluate((frame) => {
    const printed: string[] = [];
    Object.assign(window, { printed });
    window.print = () => printed.push('the app');
    const page = (frame as HTMLIFrameElement).contentWindow;
    if (page) page.print = () => printed.push('the passport');
  });
  await page.getByTestId('trip-passport-print').click();
  expect(await page.evaluate(() => (window as unknown as { printed: string[] }).printed)).toEqual([
    'the passport',
  ]);

  const [saved] = await Promise.all([
    page.waitForEvent('download'),
    page.getByTestId('trip-passport-save').click(),
  ]);
  // Escape closes it also from inside the page, where the keys do not reach the dialog.
  await preview.contentFrame().getByText('Example Inn').first().click();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('trip-passport')).toHaveCount(0);
  await expect(page.getByTestId('trip-passport-open')).toBeFocused();
  expect(saved.suggestedFilename()).toBe('synthetic-coast-trip-passport.html');
  const file = await context.newPage();
  const asked: string[] = [];
  const said: string[] = [];
  file.on('request', (request) => asked.push(request.url()));
  file.on('console', (message) => said.push(message.text()));
  // A browser on another machine (WebKit's here) gives no path of its own.
  const path = testInfo.outputPath('passport.html');
  await saved.saveAs(path);
  const html = await readFile(path, 'utf8');
  await file.route('http://passport.test/', (route) =>
    route.fulfill({ contentType: 'text/html', body: html }),
  );
  await file.goto('http://passport.test/');
  await expect(file.getByRole('heading', { level: 1 })).toHaveText('Synthetic Coast Trip');
  for (const words of ['Sample Lookout', 'Fill up before the ridge road', 'Ari']) {
    await expect(file.getByText(words).first()).toBeVisible();
  }
  expect(asked).toEqual(['http://passport.test/']);
  expect(said).toEqual([]);
});
