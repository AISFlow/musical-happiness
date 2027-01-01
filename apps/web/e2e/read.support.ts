/**
 * What the tests share of a page that has read what it shows: opening the app, waiting until
 * a page asks for nothing more, and letting what it was set to show ask for what it shows.
 * `shell.support.ts` hands them on to the tests that take them from there.
 */
import { expect, type Page } from '@playwright/test';

import { SETTLED } from './address.ts';

/**
 * Does `open`, then waits until the page, idle, asks for nothing more. What the app puts off
 * until it is idle has begun by then, every style sheet linked and not turned off is read, and
 * no font is on its way.
 *
 * Where the browser has no `requestIdleCallback` (Safari's engine) and the clock is its own, a
 * timer of 200 ms stands in for the idle turn. That is as long as the board waits there before
 * it asks for the card's dialog (`BoardPage.svelte`), which is so covered; the other fonts' rules
 * are not, which the app links after 1,500 ms there (`whenIdle` of `src/lib/fonts.ts`): a test
 * that needs them read waits with `settlePageFonts` (`file-viewer.support.ts`). Under a test's
 * clock the idle call is the clock's, in every browser, and both are covered.
 *
 * Not for a page whose clock is paused: it is never idle, and the wait fails. It fails after
 * `timeout` milliseconds of either wait, and says what is still asked for, or not read.
 */
export async function untilRead(
  page: Page,
  open: () => Promise<unknown>,
  timeout = 15_000,
): Promise<void> {
  const going = new Set<{ url: () => string }>();
  const began = (request: { url: () => string }): void => void going.add(request);
  const ended = (request: { url: () => string }): void => void going.delete(request);
  page.on('request', began).on('requestfinished', ended).on('requestfailed', ended);
  try {
    await open();
    // Idle, the page gives the test its turn after the app's own (asked first) and after a part
    // that came asked for the next; with no such call a timer of 200 ms stands in, as in the app.
    const still = async (): Promise<string[]> => {
      await page.evaluate(async () => {
        const idle = typeof requestIdleCallback === 'function' ? requestIdleCallback : undefined;
        await new Promise((turn) => (idle ? idle(turn) : setTimeout(turn, 200)));
      });
      return [...going].map((request) => request.url());
    };
    await expect.poll(still, { message: 'still asked for', timeout }).toEqual([]);
    // Asked from here, so that no handler of the page's is taken over. A sheet that could not
    // be had is a sheet with no rules, in both engines; one turned off is never read, and has
    // none. Any other without one is on its way, or never set out: told by its address.
    const unread = (): Promise<string[]> =>
      page
        .locator('link[rel="stylesheet"]')
        .evaluateAll((links: HTMLLinkElement[]) =>
          links.filter((link) => !link.disabled && !link.sheet).map((link) => link.href),
        );
    await expect.poll(unread, { message: 'style sheets linked and not read', timeout }).toEqual([]);
    await page.evaluate(async () => {
      await document.fonts.ready;
    });
  } finally {
    page.off('request', began).off('requestfinished', ended).off('requestfailed', ended);
  }
}

/**
 * Lets what a page was set to show ask for what it shows: drawn twice over, it has, and a
 * request of the test's own made then is heard after any of those.
 */
export async function heardOut(page: Page): Promise<void> {
  await page.evaluate(async () => {
    for (let frame = 0; frame < 2; frame += 1) await new Promise(requestAnimationFrame);
    await fetch(location.href, { cache: 'no-store' });
  });
}

/** Opens the app and waits for the board; fails on anything the page throws while it loads. */
export async function openApp(page: Page, address = '/'): Promise<void> {
  const errors: string[] = [];
  const onPageError = (error: Error): void => {
    errors.push(error.message);
  };
  page.on('pageerror', onPageError);
  try {
    await untilRead(page, async () => {
      await page.goto(address);
      // The whole app is read here for the first time: on a busy machine that takes its time.
      await expect(page.getByTestId('board-page')).toBeVisible({ timeout: 20_000 });
      // The address has settled on the first view of the board; then lazy chunks finish arriving.
      await expect(page).toHaveURL(SETTLED);
    });
  } finally {
    page.off('pageerror', onPageError);
  }
  expect(errors).toEqual([]);
}
