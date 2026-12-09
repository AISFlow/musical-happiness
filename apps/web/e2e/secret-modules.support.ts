/**
 * The secret accounting data module, which a body's academic and filing studios belong
 * to: off for every organization until the server's operator turns it on in `/admin`.
 * The app must have been opened with `?org=1`, whose link to the organization names it.
 */
import { expect, type Page } from '@playwright/test';

import { showSidebar, sidebar } from './shell.support.ts';
import { slashMenu } from './tables.support.ts';
import { goInside } from './wiki.support.ts';

/**
 * Turns the module on for the organization of the workspace as the operator does (the
 * password confirmed, a reason given), then comes back to the board the page was at,
 * within the app: what was in memory is kept.
 */
export async function turnOnAccountingModule(page: Page): Promise<void> {
  const back = new URL(page.url());
  await showSidebar(page);
  const href = (await sidebar(page).getByTestId('open-organization').getAttribute('href')) ?? '';
  const orgId = href.replace(/^\/org\//, '');
  expect(orgId).not.toBe('');

  await goInside(page, '/admin');
  await page.getByTestId('operator-step-up-password').fill('operator-pass-1234');
  await page.getByTestId('operator-step-up-submit').click();
  await page.getByTestId('operator-tab-plans').click();
  await page.getByTestId('operator-plans-org').fill(orgId);
  await page.getByTestId('operator-plans-read').click();
  const form = page.getByTestId('operator-secret-modules');
  await expect(form.getByTestId('operator-secret-accounting')).toHaveAttribute(
    'aria-checked',
    'false',
  );
  await form.getByTestId('operator-secret-save').click();
  await expect(form.getByTestId('operator-secret-problem')).toHaveText(
    'Enter a reason before running this operation.',
  );
  await form.getByTestId('operator-secret-accounting').click();
  await form.getByTestId('operator-secret-reason').fill('Research pilot');
  await form.getByTestId('operator-secret-save').click();
  await expect(form.getByTestId('operator-secret-saved')).toHaveText(
    'The accounting data module is on.',
  );

  await goInside(page, `${back.pathname}${back.search}`);
  await expect(page.getByTestId('board-page')).toBeVisible();
}

/** Types `/word` in the body where its caret is: the slash menu offers no option `label`. */
export async function slashLacks(page: Page, word: string, label: string | RegExp): Promise<void> {
  await page.keyboard.type(`/${word}`);
  await expect(slashMenu(page).getByRole('option', { name: label, exact: true })).toHaveCount(0);
  for (let typed = 0; typed <= word.length; typed += 1) await page.keyboard.press('Backspace');
  await expect(slashMenu(page)).toHaveCount(0);
}
