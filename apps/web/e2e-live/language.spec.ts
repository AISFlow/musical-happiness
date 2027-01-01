/**
 * The language of the interface as an account setting on the real server:
 * kept by the account, so that another device signs in to the same language;
 * `auto` following the browser; chosen in the settings and saved there.
 */
import {
  expect,
  test,
  type APIRequestContext,
  type Frame,
  type Page,
  type Request,
  type WebSocket,
} from '@playwright/test';

import { untilRead } from '../e2e/shell.support.ts';

import { person, register, signedIn, signInOnPage, watchErrors, type Schemas } from './support.ts';

async function language(api: APIRequestContext): Promise<string> {
  return ((await (await api.get('/api/v1/users/me/settings')).json()) as Schemas['UserSettings'])
    .language;
}

const languageSetting = (page: Page) =>
  page.getByTestId('settings-dialog').locator('[data-setting="language"]');

/** What kind of word a frame of the live connection is: none for bytes, which are a room's. */
function kindOf(payload: string | Buffer): unknown {
  if (typeof payload !== 'string' || !payload.startsWith('{')) return undefined;
  const told: unknown = JSON.parse(payload);
  return typeof told === 'object' && told !== null && 'type' in told ? told.type : undefined;
}

/**
 * A live connection of the document the page loads next, told that it hears of its
 * workspace. On that word the page reads its workspace anew (`live-messages.ts`), at once
 * but for the computed values of a board, of which the board shown here has none: a wait
 * that looks only after it finds those readings begun. The next document is taken to be
 * there once the page itself, not a frame inside it, has asked for a document and has
 * been navigated since. A connection opened before that is the former document's, which
 * may open one anew on a timer while it is still there, and is passed over; one that
 * takes the place of another is as good.
 */
async function subscribed(page: Page): Promise<void> {
  let leaving = false;
  let committed = false;
  let heard = false;
  const sockets: WebSocket[] = [];
  const told = ({ payload }: { payload: string | Buffer }): void => {
    heard ||= kindOf(payload) === 'workspaceSubscribed';
  };
  const asked = (request: Request): void => {
    leaving ||= request.isNavigationRequest() && request.frame() === page.mainFrame();
  };
  // A step within the document (`pushState`, or a step back through the history) is told as
  // a navigation too: it counts only after the page asked for a document, which such a step
  // never does. One made between that request and the next document would count. The page
  // makes one there only where its layers took over two seconds to give their entries of
  // the history back, which is as long as the change of language waits for them
  // (`SettingsDialog.svelte`).
  const navigated = (frame: Frame): void => {
    committed ||= leaving && frame === page.mainFrame();
  };
  const opened = (socket: WebSocket): void => {
    if (committed) sockets.push(socket.on('framereceived', told));
  };
  page.on('request', asked).on('framenavigated', navigated).on('websocket', opened);
  try {
    const message = 'a live connection of the page loaded anew hears of its workspace';
    await expect.poll(() => heard, { message, timeout: 15_000 }).toBe(true);
  } finally {
    page.off('request', asked).off('framenavigated', navigated).off('websocket', opened);
    for (const socket of sockets) socket.off('framereceived', told);
  }
}

test('the account keeps the language: another device signs in to it, and auto follows the browser', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const who = person('polyglot');
  await register(base, who);
  const api = await signedIn(base, who);
  expect(await language(api)).toBe('auto');
  // Chosen on another device.
  await api.patch('/api/v1/users/me/settings', { data: { language: 'ko' } });

  // A new device, whose browser asks for English: signed out, it is in English.
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto('/');
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await signInOnPage(page, who);
  // Signed in, it follows the account: the page loads again in Korean.
  await expect(page.locator('html')).toHaveAttribute('lang', 'ko');
  await expect(page.getByTestId('app-shell')).toBeVisible();
  await page.getByTestId('open-settings').click();
  await expect(languageSetting(page).getByRole('button')).toContainText('한국어');

  // Back to automatic in the settings: saved, and the page is the browser's English again.
  await languageSetting(page).getByRole('button').click();
  await page.getByRole('option', { name: /^자동 \(English\)/ }).click();
  await expect.poll(() => language(api)).toBe('auto');
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expect(page.getByTestId('app-shell')).toBeVisible();

  // Another language chosen here is the account's, and stays over a reload.
  await page.getByTestId('open-settings').click();
  await languageSetting(page).getByRole('button').click();
  await page.getByRole('combobox', { name: 'Search languages' }).fill('ko');
  // The page that loads again for it is up, and has an answer to all it asked for since the
  // choice, before it is loaded once more: what a load cuts off on its way (the test's own
  // doing here) is told as errors by Safari's engine. The live connection is no request of
  // the page's that waits for an answer; what the page reads once it is told that the
  // connection hears of the workspace is, so that word is waited for first.
  await untilRead(page, async () => {
    await Promise.all([subscribed(page), page.getByRole('option', { name: '한국어' }).click()]);
    await expect.poll(() => language(api)).toBe('ko');
    await expect(page.locator('html')).toHaveAttribute('lang', 'ko');
    await expect(page.getByTestId('app-shell')).toBeVisible();
  });
  await page.reload();
  await expect(page.getByTestId('app-shell')).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'ko');

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});
