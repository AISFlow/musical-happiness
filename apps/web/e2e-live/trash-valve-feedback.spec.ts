/**
 * Live end-to-end tests for Wave 27A:
 * - Soft-delete Trash dialog (quota note, inline permanent delete confirmation, empty state)
 * - Zero-external-script native in-app Feedback dialog wired directly to `POST /api/v1/feedback`
 * - PIPA Article 35 self-service portable `.zip` export control in Account Settings.
 */
import { expect, test } from '@playwright/test';

import { boardMenu, chooseFromMenu, sidebar } from '../e2e/shell.support.ts';

import {
  madeABoard,
  person,
  putAwayWelcomeBoard,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

test('soft-delete trash purges permanently and native feedback submits without external scripts', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('trashfb');
  await register(base, owner);
  const api = await signedIn(base, owner);
  await putAwayWelcomeBoard(api);

  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, owner);

  // 1. Create a board, soft-delete it, inspect Trash quota notice, and permanently purge it.
  const made = page.waitForResponse(madeABoard);
  await sidebar(page).getByTestId('add-board').click();
  await page.getByTestId('template-picker').getByTestId('empty-board').click();
  await made;
  const title = page.getByTestId('top-bar').getByTestId('board-title');
  await title.fill('Purge Target Board');
  await title.press('Enter');

  await chooseFromMenu(page, boardMenu(page, 'Purge Target Board'), 'delete');
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click();

  await sidebar(page).getByTestId('open-trash').click();
  const trashDialog = page.getByTestId('board-trash');
  await expect(trashDialog).toBeVisible();
  await expect(trashDialog.getByTestId('trash-quota-note')).toBeVisible();
  await expect(trashDialog.locator('[data-trash-item="Purge Target Board"]')).toBeVisible();
  await trashDialog.locator('[data-trash-item="Purge Target Board"] [data-purge]').click();
  await trashDialog.locator('[data-trash-item="Purge Target Board"] [data-confirm-purge]').click();
  await expect(trashDialog.locator('[data-trash-item="Purge Target Board"]')).toHaveCount(0);
  await trashDialog.getByTestId('trash-empty-button').click();
  await trashDialog.getByTestId('trash-empty-confirm-submit').click();
  await expect(trashDialog.getByTestId('trash-empty')).toBeVisible();
  await trashDialog.getByRole('button', { name: 'Close' }).first().click();

  // 2. Open zero-script native Feedback dialog and submit directly to fvoci backend.
  await sidebar(page).getByTestId('open-feedback').click();
  const fbDialog = page.getByTestId('feedback-dialog');
  await expect(fbDialog).toBeVisible();
  await fbDialog.getByTestId('feedback-category-feature').click();
  await fbDialog.getByTestId('feedback-summary').fill('Trash keyboard shortcut');
  await fbDialog.getByTestId('feedback-message').fill('A shortcut to open Trash would help.');
  await fbDialog.getByTestId('feedback-submit').click();
  await expect(fbDialog.getByTestId('feedback-sent')).toBeVisible();
  await fbDialog.getByRole('button', { name: 'Close' }).first().click();

  // Verify zero third-party external scripts exist on the page.
  const externalScripts = await page.evaluate(() =>
    [...document.scripts]
      .map((s) => s.src)
      .filter((src) => src !== '' && !src.startsWith(location.origin)),
  );
  expect(externalScripts).toEqual([]);

  // 3. Account settings shows the PIPA Art. 35 portable ZIP archive download button.
  await sidebar(page).getByTestId('open-settings').click();
  await expect(page.getByTestId('export-personal-archive')).toBeVisible();
  expect(errors).toEqual([]);
});
