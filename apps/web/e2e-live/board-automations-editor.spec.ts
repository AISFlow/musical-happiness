/**
 * The editor of a board's rules on the real server, where the engines differ in
 * their timing and in their fields: a save that answers late leaves an editor
 * opened since as it is; a save sends no switch, so a rule turned off in
 * another tab stays off; the days after today are taken as typed, a minus
 * first, and an empty field holds the save; the arrow keys on the select of
 * kinds choose a kind, and only "Add" adds a part.
 */
import { type APIRequestContext, expect, type Locator, type Page, test } from '@playwright/test';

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

type Board = Awaited<ReturnType<typeof makeBoard>>;

/** Where the board's rules are, on the server. */
function rulesOf(board: Board): string {
  return `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/automations`;
}

/** Makes a rule that comments on every new card: its id. */
async function makeRule(api: APIRequestContext, board: Board, name: string): Promise<string> {
  const made = await api.post(rulesOf(board), {
    data: {
      name,
      trigger: { type: 'cardCreated' },
      actions: [{ type: 'addComment', text: 'Hello.' }],
    },
  });
  expect(made.ok(), await made.text()).toBe(true);
  return ((await made.json()) as Schemas['Automation']).id;
}

/** The rule `id` as the server holds it. */
async function ruleOf(api: APIRequestContext, board: Board, id: string) {
  const rules = (await (await api.get(rulesOf(board))).json()) as Schemas['Automation'][];
  const rule = rules.find((one) => one.id === id);
  if (!rule) throw new Error(`no rule ${id}`);
  return rule;
}

/** A signed-in page of the board, its errors watched. */
async function boardPage(page: Page, board: Board, who: ReturnType<typeof person>) {
  const errors = watchErrors(page);
  await page.goto(boardPath(board, board.viewId));
  await signInOnPage(page, who);
  return errors;
}

/** Opens the board's automations from "…" of the view. */
async function openAutomations(page: Page): Promise<Locator> {
  await page.getByRole('button', { name: 'View menu' }).click();
  await page.locator('[data-action="automations"]').click();
  const sheet = page.getByTestId('automations');
  await expect(sheet).toBeVisible();
  return sheet;
}

/** The row of the rule called `name` in the list. */
function row(sheet: Locator, name: string): Locator {
  return sheet.getByTestId('automation-rule').filter({ hasText: name });
}

/** A board of the owner's, and the owner's API. */
async function start(baseURL: string | undefined, prefix: string) {
  const base = baseURL ?? '';
  const owner = person(prefix);
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, { title: 'Rules', cards: [{ title: 'One' }] });
  return { base, owner, api, board };
}

test('a save that answers late leaves the editor opened since as it is', async ({
  browser,
  baseURL,
}) => {
  const { base, owner, api, board } = await start(baseURL, 'late-save');
  const alpha = await makeRule(api, board, 'Alpha');
  await makeRule(api, board, 'Beta');
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = await boardPage(page, board, owner);
  // Alpha's save is held until Beta's editor is open and typed into.
  let release = (): void => undefined;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(`**/automations/${alpha}`, async (route) => {
    if (route.request().method() !== 'PATCH') return route.fallback();
    await held;
    return route.continue();
  });

  let sheet = await openAutomations(page);
  await row(sheet, 'Alpha').getByTestId('automation-edit').click();
  await sheet.getByTestId('automation-name').fill('Alpha renamed');
  const sent = page.waitForRequest((request) => request.method() === 'PATCH');
  await sheet.getByTestId('automation-save').click();
  await sent;
  // While it saves, the editor is not left but with the sheet.
  await expect(sheet.getByRole('button', { name: 'Cancel' })).toBeDisabled();
  await sheet.getByRole('button', { name: 'Close' }).click();
  await expect(sheet).toBeHidden();
  sheet = await openAutomations(page);
  await row(sheet, 'Beta').getByTestId('automation-edit').click();
  await sheet.getByTestId('automation-name').fill('Beta draft typed');

  const answered = page.waitForResponse((response) => response.request().method() === 'PATCH');
  release();
  expect((await answered).ok()).toBe(true);
  await expect.poll(async () => (await ruleOf(api, board, alpha)).name).toBe('Alpha renamed');
  // Past the answer: Beta's editor is open, with what was typed into it.
  await expect(sheet.getByTestId('automation-editor')).toBeVisible();
  await expect(sheet.getByTestId('automation-name')).toHaveValue('Beta draft typed');
  await expect(sheet.getByTestId('automation-save')).toBeEnabled();
  // Returning to the list shows Alpha's late save without a manual reload.
  await sheet.getByRole('button', { name: 'Cancel' }).click();
  await expect(row(sheet, 'Alpha renamed')).toBeVisible();

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});

test('a rule turned off in another tab stays off when this tab saves it', async ({
  browser,
  baseURL,
}) => {
  const { base, owner, api, board } = await start(baseURL, 'two-tabs');
  const busy = await makeRule(api, board, 'Busy');
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const [mine, theirs] = [await context.newPage(), await context.newPage()];
  const errors = await boardPage(mine, board, owner);
  // The other tab has the session the first signed into.
  errors.push(...watchErrors(theirs));
  await theirs.goto(boardPath(board, board.viewId));

  const editing = await openAutomations(mine);
  await row(editing, 'Busy').getByTestId('automation-edit').click();
  const switching = await openAutomations(theirs);
  const theirSwitch = row(switching, 'Busy').getByRole('switch');
  await theirSwitch.click();
  await expect(theirSwitch).toHaveAttribute('aria-checked', 'false');
  await expect.poll(async () => (await ruleOf(api, board, busy)).enabled).toBe(false);

  await editing.getByTestId('automation-name').fill('Busy renamed');
  const sent = mine.waitForRequest((request) => request.method() === 'PATCH');
  await editing.getByTestId('automation-save').click();
  // What the editor saves is the rule; its switch is the switch's.
  expect(Object.keys((await sent).postDataJSON() as object)).not.toContain('enabled');
  const renamed = row(editing, 'Busy renamed');
  await expect(renamed.getByRole('switch')).toHaveAttribute('aria-checked', 'false');
  const held = await ruleOf(api, board, busy);
  expect([held.name, held.enabled]).toEqual(['Busy renamed', false]);

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});

test('the days after today are taken as typed, and an empty field holds the save', async ({
  browser,
  baseURL,
}) => {
  const { base, owner, api, board } = await start(baseURL, 'days');
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = await boardPage(page, board, owner);
  const sheet = await openAutomations(page);
  await sheet.getByTestId('automation-new').click();
  await sheet.getByTestId('automation-name').fill('Due in a while');
  await sheet.getByTestId('automation-action').selectOption('setProperty');
  await sheet.getByTestId('automation-action-property').selectOption('due');
  await sheet.getByTestId('automation-action-date').selectOption('today');
  const days = sheet.getByTestId('automation-action-days');
  const save = sheet.getByTestId('automation-save');

  // Typed over what is there, a minus first: what the field holds is what was typed.
  await days.fill('5');
  await days.selectText();
  await days.pressSequentially('-3');
  await expect(days).toHaveValue('-3');
  await expect(save).toBeEnabled();
  // Emptied, it stays empty, says what it takes, and holds the save.
  await days.fill('');
  await expect(days).toHaveValue('');
  await expect(sheet.getByTestId('automation-action-days-wrong')).toBeVisible();
  await expect(save).toBeDisabled();
  await days.pressSequentially('-3');
  await expect(sheet.getByTestId('automation-action-days-wrong')).toBeHidden();
  await save.click();
  await expect(row(sheet, 'Due in a while')).toBeVisible();

  const rules = (await (await api.get(rulesOf(board))).json()) as Schemas['Automation'][];
  expect(rules.map((rule) => rule.actions)).toEqual([
    [{ type: 'setProperty', propertyId: 'due', value: { kind: 'today', days: -3 } }],
  ]);
  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});

test('the arrow keys choose a kind of part, and only “Add” adds one', async ({
  browser,
  baseURL,
}) => {
  const { base, owner, api, board } = await start(baseURL, 'add-part');
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = await boardPage(page, board, owner);
  const sheet = await openAutomations(page);
  await sheet.getByTestId('automation-new').click();
  const conditions = sheet.getByTestId('automation-condition');
  await expect(conditions).toHaveCount(0);

  const kind = sheet.getByTestId('automation-add-condition-kind');
  await kind.focus();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await expect(conditions).toHaveCount(0);
  const chosen = await kind.inputValue();
  await sheet.getByTestId('automation-add-condition').click();
  await expect(conditions).toHaveCount(1);
  await expect(conditions).toHaveValue(chosen);

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});

test('cancelling nested delete keeps focus inside the sheet and closing returns focus to View menu', async ({
  browser,
  baseURL,
}) => {
  const { base, owner, api, board } = await start(baseURL, 'sheet-focus');
  await makeRule(api, board, 'Keep me');
  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = await boardPage(page, board, owner);

  const viewMenu = page.getByRole('button', { name: 'View menu' });
  const sheet = await openAutomations(page);
  const del = row(sheet, 'Keep me').getByTestId('automation-delete');
  await del.focus();
  await del.click();

  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await expect(del).toBeFocused();

  await page.keyboard.press('Escape');
  await expect(sheet).toBeHidden();
  await expect(viewMenu).toBeFocused();

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});
