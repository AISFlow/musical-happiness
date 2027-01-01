/**
 * `untilRead` of `read.support.ts`, on a page of the test's own: a style sheet turned off and
 * one that could not be had end the wait, and one on its way since before the wait began,
 * which no request tells of, fails it and is named.
 */
import { expect, test } from '@playwright/test';

import { untilRead } from './read.support.ts';

const SHEETS = 'https://sheets.test/';

test('untilRead passes a style sheet turned off and one not to be had, and names one not read', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'a page of the test’s own: once for an engine');
  let letGo = (): void => undefined;
  const held = new Promise<void>((resolve) => {
    letGo = resolve;
  });
  let reached = (): void => undefined;
  const asked = new Promise<void>((resolve) => {
    reached = resolve;
  });
  await page.route(`${SHEETS}**`, async (route) => {
    if (route.request().url().endsWith('held.css')) {
      reached();
      await held;
    }
    await route.abort();
  });
  const link = (name: string, more = ''): string =>
    `<link rel="stylesheet" href="${SHEETS}${name}" ${more}>`;
  const two = link('off.css', 'disabled') + link('lost.css');
  try {
    await untilRead(page, () => page.setContent(two), 2000);
    // The one turned off has no sheet and is not waited for; the one not to be had has one.
    const sheets = page
      .locator('link')
      .evaluateAll((links: HTMLLinkElement[]) => links.map((link) => link.sheet !== null));
    expect(await sheets).toEqual([false, true]);

    await page.evaluate((markup) => {
      document.head.insertAdjacentHTML('beforeend', markup);
    }, link('held.css'));
    // A request is told of as it is handed to its route, whoever listens then: the wait begun
    // only now has not heard of this one, and has to find it by its link.
    await asked;
    const waited = untilRead(page, () => Promise.resolve(), 500);
    await expect(waited).rejects.toThrow(/style sheets linked and not read[^]*held\.css/);
  } finally {
    letGo();
  }
});
