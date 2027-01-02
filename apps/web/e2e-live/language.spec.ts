/**
 * The language of the interface as an account setting on the real server:
 * kept by the account, so that another device signs in to the same language;
 * `auto` following the browser; chosen in the settings and saved there.
 */
import {
  expect,
  test,
  type APIRequestContext,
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
 * workspace, and still open. On that word the page reads its workspace anew
 * (`live-messages.ts`), at once but for the computed values of a board, of which the board
 * shown here has none: a wait that looks only after it finds those readings begun.
 *
 * The word counts only once the next document is parsed: the page itself, not a frame inside
 * it, has asked for a document, and `domcontentloaded` was told since. Until it is replaced
 * the former document may still take a step within itself (`pushState`, or a step back
 * through the history), which is told as a navigation but never as that event, and may open a
 * connection anew on a timer, whose word comes before it. That the connection is open does
 * not tell the two documents apart: in Chromium Playwright may not say that one still open
 * when its document was replaced has closed. The next document connects only after answers to
 * what its one module script asks for, and that script runs right before the event; were its
 * word told sooner all the same, this would wait in vain and fail, not pass. A connection
 * that takes the place of another is as good.
 */
async function subscribed(page: Page): Promise<void> {
  let leaving = false;
  let parsed = false;
  const heard = new Set<WebSocket>();
  const unfollow: (() => void)[] = [];
  const asked = (request: Request): void => {
    leaving ||= request.isNavigationRequest() && request.frame() === page.mainFrame();
  };
  const loaded = (): void => {
    parsed ||= leaving;
  };
  const opened = (socket: WebSocket): void => {
    const told = ({ payload }: { payload: string | Buffer }): void => {
      if (parsed && kindOf(payload) === 'workspaceSubscribed') heard.add(socket);
    };
    socket.on('framereceived', told);
    unfollow.push(() => socket.off('framereceived', told));
  };
  page.on('request', asked).on('domcontentloaded', loaded).on('websocket', opened);
  try {
    const message = 'a live connection of the page loaded anew hears of its workspace';
    const open = () => [...heard].some((socket) => !socket.isClosed());
    await expect.poll(open, { message, timeout: 15_000 }).toBe(true);
  } finally {
    page.off('request', asked).off('domcontentloaded', loaded).off('websocket', opened);
    for (const stop of unfollow) stop();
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
