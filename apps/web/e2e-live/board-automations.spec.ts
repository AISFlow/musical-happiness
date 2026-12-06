/**
 * A board's automations on the real server. Its admin makes a rule in the sheet
 * of "…" ("when Status changes to Done, then comment and set the note"), moves
 * a card into Done by its menu, and what the rule did shows on the admin's own
 * page and, live, in the card another member has open: the comment signed by
 * the rule, the note it set; its log says it applied. On a phone every screen
 * of the sheet (the list, a log, a dry run, the builder) fits the width, with
 * 16px fields and targets of 44px.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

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

function column(page: Page, name: string) {
  return page.locator('[data-column]').filter({
    has: page.locator('h2').filter({ hasText: new RegExp(`^\\s*${name}\\s*$`) }),
  });
}

/** Opens the board's automations from "…" of the view. */
async function openAutomations(page: Page) {
  await page.getByRole('button', { name: 'View menu' }).click();
  await page.locator('[data-action="automations"]').click();
  const sheet = page.getByTestId('automations');
  await expect(sheet).toBeVisible();
  return sheet;
}

test('a rule made in the sheet runs on a card moved on the board, and the other member sees it live', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('rules');
  const other = person('onlooker');
  await register(base, owner);
  await register(base, other);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'Releases',
    cards: [{ title: 'Ship the build', status: 'Doing' }],
    members: [{ who: other, role: 'editor' }],
  });
  const cardId = board.cards['Ship the build'] ?? '';

  const first = await (await browser.newContext({ locale: 'en-US', baseURL: base })).newPage();
  const second = await (await browser.newContext({ locale: 'en-US', baseURL: base })).newPage();
  const errors = [first, second].map(watchErrors);
  for (const [page, who] of [
    [first, owner],
    [second, other],
  ] as const) {
    await page.goto(boardPath(board, board.viewId));
    await signInOnPage(page, who);
    await expect(column(page, 'Doing').getByText('Ship the build')).toBeVisible();
  }
  // Only an admin is offered the automations.
  await second.getByRole('button', { name: 'View menu' }).click();
  await expect(second.locator('[data-action="export-csv"]')).toBeVisible();
  await expect(second.locator('[data-action="automations"]')).toHaveCount(0);
  await second.keyboard.press('Escape');

  const sheet = await openAutomations(first);
  await sheet.getByTestId('automation-new').click();
  await sheet.getByTestId('automation-name').fill('Close on done');
  await sheet.getByTestId('automation-trigger').selectOption('propertyChanged');
  await sheet.getByTestId('automation-trigger-property').selectOption('status');
  await sheet.getByTestId('automation-trigger-to').selectOption(board.options.Done ?? '');
  await sheet.getByTestId('automation-action-comment').fill('Shipped, closed by the rule.');
  await sheet.getByTestId('automation-add-action-kind').selectOption('setProperty');
  await sheet.getByTestId('automation-add-action').click();
  const then = sheet.getByRole('group', { name: 'Then 2' });
  await then.getByTestId('automation-action-property').selectOption('note');
  await then.getByTestId('automation-action-value').fill('Released');
  await sheet.getByTestId('automation-save').click();
  const rule = sheet.getByTestId('automation-rule');
  await expect(rule).toContainText('Close on done');
  await expect(rule).toContainText('A property changes: Status → Done');
  await expect(rule.getByRole('switch')).toHaveAttribute('aria-checked', 'true');
  await first.keyboard.press('Escape');
  await expect(sheet).toBeHidden();

  // The other member has the card open; the admin moves it into Done by its menu.
  await second.goto(boardPath(board, board.viewId, cardId));
  await expect(second.getByTestId('card-dialog')).toBeVisible();
  await first.getByRole('button', { name: 'Card menu: Ship the build' }).click();
  await first.locator('[data-action="move"]').click();
  await first.locator('[data-action^="to-"]').filter({ hasText: 'Done' }).click();
  await expect(column(first, 'Done').getByText('Ship the build')).toBeVisible();

  // Live, in the card the other member has open: the rule's comment, signed by it.
  const theirs = second.getByTestId('card-comments').locator('[data-comment]');
  await expect(theirs).toContainText('Shipped, closed by the rule.');
  await expect(theirs.getByTestId('comment-automation')).toHaveText('Automation');
  await expect(theirs).toContainText('Close on done');
  // And on the admin's own page, which made the change.
  await first.goto(boardPath(board, board.viewId, cardId));
  const mine = first.getByTestId('card-comments').locator('[data-comment]');
  await expect(mine.getByTestId('comment-automation')).toBeVisible();
  const card = (await (
    await api.get(`/api/v1/w/${board.workspaceId}/cards/${cardId}`)
  ).json()) as Schemas['Card'];
  expect(card.properties.note).toBe('Released');

  // Its log says it applied, on that card.
  await first.goBack();
  const again = await openAutomations(first);
  await again.getByTestId('automation-runs-open').click();
  const runs = again.getByTestId('automation-runs').locator('li');
  await expect(runs).toHaveCount(1);
  await expect(runs).toHaveAttribute('data-outcome', 'applied');
  await expect(runs).toContainText('Ship the build');

  await api.dispose();
  await first.context().close();
  await second.context().close();
  expect(errors.flat()).toEqual([]);
});

/**
 * What a screen of the sheet holds that a finger presses or types into: how far it runs
 * past the width, the sizes of the text of its fields, and how many targets are less
 * than 44px either way (a switch and a checkbox by their labels).
 */
async function measure(sheet: Locator) {
  return sheet.evaluate((root) => {
    const shown = (element: Element) => {
      const box = element.getBoundingClientRect();
      return box.width > 1 && box.height > 1;
    };
    const fields = [...root.querySelectorAll('input:not([type=checkbox]), select, textarea')];
    const targets = [
      ...root.querySelectorAll('button:not([role=switch]), select, input:not([type=checkbox])'),
      ...root.querySelectorAll('label:has(input[type=checkbox]), label:has([role=switch])'),
    ].filter(shown);
    return {
      overflow: root.scrollWidth - root.clientWidth,
      fonts: [...new Set(fields.filter(shown).map((field) => getComputedStyle(field).fontSize))],
      short: targets
        .map((target) => target.getBoundingClientRect())
        .filter((box) => Math.min(box.width, box.height) < 43.5).length,
    };
  });
}

test('on a phone every screen of the sheet fits, with 16px fields and a finger’s targets', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('phone-rules');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, { title: 'Pocket', cards: [{ title: 'Call back' }] });
  const rules = `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/automations`;
  const made = await api.post(rules, {
    data: {
      name: 'Greet every new card on this board',
      trigger: { type: 'cardCreated' },
      actions: [{ type: 'addComment', text: 'Welcome.' }],
    },
  });
  expect(made.ok(), await made.text()).toBe(true);
  // A card the rule runs on, so that its log has a line.
  const card = await api.post(`/api/v1/w/${board.workspaceId}/boards/${board.boardId}/cards`, {
    data: { title: 'Late call' },
  });
  const cardId = ((await card.json()) as Schemas['Card']).id;
  const context = await browser.newContext({
    locale: 'en-US',
    baseURL: base,
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId));
  await signInOnPage(page, owner);
  const sheet = await openAutomations(page);
  const fits = { overflow: 0, fonts: ['16px'], short: 0 };

  await expect(sheet.getByTestId('automation-rule')).toBeVisible();
  expect(await measure(sheet), 'the list').toEqual({ ...fits, fonts: [] });

  await sheet.getByTestId('automation-runs-open').click();
  await expect(sheet.getByTestId('automation-runs').locator('li')).toHaveCount(1);
  expect(await measure(sheet), 'the log').toEqual({ ...fits, fonts: [] });
  await sheet.getByTestId('automation-back').click();

  await sheet.getByTestId('automation-try').click();
  await sheet.getByTestId('automation-dry-run-card').selectOption(cardId);
  await sheet.getByTestId('automation-dry-run-go').click();
  await expect(sheet.locator('[data-verdict]')).toHaveCount(1);
  expect(await measure(sheet), 'the dry run').toEqual(fits);
  await sheet.getByTestId('automation-back').click();

  await sheet.getByTestId('automation-new').click();
  await sheet.getByTestId('automation-add-condition-kind').selectOption('propertyEquals');
  await sheet.getByTestId('automation-add-condition').click();
  await sheet.getByTestId('automation-add-action-kind').selectOption('notifyUsers');
  await sheet.getByTestId('automation-add-action').click();
  expect(await measure(sheet), 'the builder').toEqual(fits);
  await expect(page.locator('body')).toHaveJSProperty('scrollWidth', 390);
  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});
