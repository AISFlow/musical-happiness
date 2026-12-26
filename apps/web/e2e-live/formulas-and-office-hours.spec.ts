/**
 * Formulas, rollups and office hours on the real server.
 *
 * A formula and a rollup of a board show what the server computes of a
 * card, read only, and follow a change made elsewhere without a reload; the
 * formula's editor tries what is typed on the board (its type, or what is
 * wrong and where) and saves only what the server found nothing wrong with.
 *
 * A booking page made in a board's share dialog offers its slots to anyone
 * with its link, signed in as nobody, on a phone, on their own clock. Of two
 * guests who chose the same slot, the first books it and the second is told
 * that it was taken first (409) and sees it no more, nor the one after it,
 * which the time the host keeps free takes; the first saves its invite, and the
 * second reads the page on another clock. The booking is a card
 * on the board. Its host cancels it in one press, and a new link leaves the
 * old one opening nothing.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type APIRequestContext, type Browser, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

async function ok(answer: Awaited<ReturnType<APIRequestContext['get']>>): Promise<void> {
  expect(answer.ok(), await answer.text()).toBe(true);
}

test('a formula and a rollup show what the server computes, and the editor tries a formula first', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('formulas');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, { title: 'Estimates', cards: [{ title: 'Write the draft' }] });
  await ok(
    await api.patch(`/api/v1/w/${board.workspaceId}/containers/${board.boardId}`, {
      data: {
        updatedCardProperties: [
          { id: 'est', name: 'Estimate', type: 'number', options: [] },
          {
            id: 'double',
            name: 'Double',
            type: 'formula',
            options: [],
            formula: 'prop("Estimate") * 2',
          },
          {
            id: 'parts',
            name: 'Parts',
            type: 'rollup',
            options: [],
            rollup: { source: 'subCards', aggregate: 'count' },
          },
        ],
      },
    }),
  );
  const cardId = board.cards['Write the draft'] ?? '';
  const estimate = (value: string) =>
    api.patch(`/api/v1/w/${board.workspaceId}/cards/${cardId}`, {
      data: { updatedProperties: { est: value } },
    });
  await ok(await estimate('3'));
  await ok(
    await api.post(`/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`, {
      data: { title: 'Outline', parentId: cardId },
    }),
  );

  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId, cardId));
  await signInOnPage(page, owner);
  const dialog = page.getByTestId('card-dialog');
  const row = (name: string) => dialog.locator('[data-property]').filter({ hasText: name });
  await expect(row('Double')).toContainText('6');
  await expect(row('Parts')).toContainText('1');

  // Changed elsewhere: read again, without a reload.
  await ok(await estimate('5'));
  await expect(row('Double')).toContainText('10');

  // The editor of the formula, from the property's menu.
  await row('Double').getByTestId('property-name').click();
  await page.getByTestId('property-menu').locator('[data-action="settings"]').click();
  const settings = page.getByTestId('computed-settings');
  const text = settings.getByTestId('formula-text');
  const preview = settings.getByTestId('formula-preview');
  await expect(text).toHaveValue('prop("Estimate") * 2');
  await text.fill('prop("Nothing") + 1');
  await expect(preview).toContainText(
    /The board has no property of this name \(at character \d+\)/,
  );
  await expect(settings.getByTestId('formula-save')).toBeDisabled();
  await text.fill('prop("Estimate") / 0');
  await expect(preview).toContainText('Comes to a number');
  await text.fill('prop("Estimate") + 1');
  await expect(preview).toContainText('Comes to a number');
  await settings.getByTestId('formula-save').click();
  await expect(settings).toHaveCount(0);
  await expect(row('Double')).toContainText('6');
  const stored = (await (
    await api.get(`/api/v1/w/${board.workspaceId}/containers/${board.boardId}`)
  ).json()) as Schemas['Container'];
  expect(stored.cardProperties.find(({ id }) => id === 'double')?.formula).toBe(
    'prop("Estimate") + 1',
  );
  await api.dispose();
  expect(errors).toEqual([]);
});

/** A guest on a phone in Seoul, signed in as nobody, on the page of `path`. */
async function guest(
  browser: Browser,
  base: string,
  path: string,
): Promise<{ page: Page; errors: string[] }> {
  const context = await browser.newContext({
    locale: 'en-US',
    baseURL: base,
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    timezoneId: 'Asia/Seoul',
  });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto(path);
  await expect(page.getByRole('heading', { name: 'Thesis office hours' })).toBeVisible();
  await expect(page.getByText('Times are shown in your time zone, Asia/Seoul.')).toBeVisible();
  return { page, errors };
}

/** Chooses the slot that starts at `start` and fills in who books it. */
async function choose(page: Page, start: string, name: string): Promise<void> {
  await page.locator(`[data-testid="booking-slot"][data-start="${start}"]`).click();
  await page.getByTestId('booking-name').fill(name);
  await page.getByTestId('booking-email').fill(`${name.toLowerCase()}@example.test`);
}

test('a slot of office hours is booked once: the second guest is told it was taken first', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('office-hours');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const shared = workspaces.find((one) => one.kind === 'shared');
  if (!shared) throw new Error('no shared workspace');
  const board = await makeBoard(api, { title: 'Advising', workspaceId: shared.id });

  // The host makes the page in the board's share dialog.
  const host = await (await browser.newContext({ locale: 'en-US', baseURL: base })).newPage();
  const hostErrors = watchErrors(host);
  await host.goto(boardPath(board, board.viewId));
  await signInOnPage(host, owner);
  await host.getByTestId('share-board').click();
  const share = host.getByTestId('share-dialog');
  const section = share.getByTestId('booking-pages');
  await expect(section.getByText('No booking pages on this board yet.')).toBeVisible();
  await section.getByTestId('booking-pages-new').click();
  const editor = section.getByTestId('booking-editor');
  await editor.getByTestId('booking-editor-title').fill('Thesis office hours');
  await editor.getByTestId('booking-editor-bufferAfterMinutes').fill('15');
  await editor.getByTestId('booking-editor-maxBookingsPerDay').fill('3');
  await editor.getByTestId('booking-editor-save').click();
  await expect(editor).toHaveCount(0);
  const item = section.getByTestId('booking-page-item');
  await expect(item).toContainText('Thesis office hours');
  const link = (await item.getByTestId('booking-page-link').getAttribute('href')) ?? '';
  expect(link).toMatch(/\/book\/[^/]+$/);
  const path = new URL(link).pathname;
  await host.keyboard.press('Escape');
  await expect(share).toHaveCount(0);

  // Two guests choose the same slot; the first to ask books it.
  const { page: first, errors: firstErrors } = await guest(browser, base, path);
  const { page: second, errors: secondErrors } = await guest(browser, base, path);
  const start = (await first.getByTestId('booking-slot').first().getAttribute('data-start')) ?? '';
  expect(Number(start)).toBeGreaterThan(Date.now());
  await choose(first, start, 'Ada');
  await choose(second, start, 'Grace');
  await first.getByTestId('booking-submit').click();
  await expect(first.getByTestId('booking-booked')).toContainText('ada@example.test');
  const saving = first.waitForEvent('download');
  await first.getByTestId('booking-invite').click();
  const invite = await saving;
  expect(invite.suggestedFilename()).toBe('Thesis office hours.ics');
  const event = await readFile(await invite.path(), 'utf8');
  const startsAt = new Date(Number(start)).toISOString().replace(/[-:]|\.\d+/g, '');
  expect(event).toContain(`\r\nDTSTART:${startsAt}\r\n`);
  expect(event).not.toContain(path.split('/').at(-1) ?? path);
  const claims: number[] = [];
  second.on('response', (answer) => {
    if (answer.url().endsWith('/slots')) claims.push(answer.status());
  });
  await second.getByTestId('booking-submit').click();
  await expect(second.getByTestId('booking-problem')).toHaveText(
    'Someone booked that time first. Choose another.',
  );
  expect(claims).toEqual([409]);
  await expect(second.locator(`[data-start="${start}"]`)).toHaveCount(0);
  // Fifteen minutes are kept free after it: the half hour right after it is gone too.
  const rightAfter = String(Number(start) + 30 * 60_000);
  await expect(second.locator(`[data-start="${rightAfter}"]`)).toHaveCount(0);
  // What was typed is kept for the next slot chosen.
  await second.getByTestId('booking-slot').first().click();
  await expect(second.getByTestId('booking-name')).toHaveValue('Grace');
  await second.getByTestId('booking-zone').selectOption('Pacific/Auckland');
  await expect(second.getByTestId('booking-form')).toContainText('Pacific/Auckland (GMT+1');
  const overflow = await second.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);

  // The booking is a card on the board.
  await expect
    .poll(async () => {
      const cards = (await (
        await api.get(`/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`)
      ).json()) as Schemas['Card'][];
      return cards.map((card) => card.title);
    })
    .toContain('Thesis office hours · Ada');

  // The host sees it and cancels it in one press, then gives the page a new link.
  await host.getByTestId('share-board').click();
  await section.getByTestId('booking-page-slots').click();
  const slot = section.getByTestId('booked-slot');
  await expect(slot).toHaveCount(1);
  await expect(slot).toContainText('Ada · ada@example.test');
  await slot.getByTestId('booked-slot-cancel').click();
  await expect(slot).toHaveAttribute('data-status', 'cancelled');
  await section.getByTestId('booking-page-rotate').click();
  await expect(section.getByText('The old link no longer works.')).toBeVisible();
  await expect(item.getByTestId('booking-page-link')).not.toHaveAttribute('href', link);
  await first.reload();
  await expect(first.getByTestId('booking-missing')).toBeVisible();

  await api.dispose();
  expect([...firstErrors, ...secondErrors]).toEqual([]);
  expect(hostErrors).toEqual([]);
});
