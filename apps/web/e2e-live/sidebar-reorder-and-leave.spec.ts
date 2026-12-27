/**
 * Live E2E coverage for two sidebar operations wired in wave 31:
 *   1. `reorderCategoryContainers` (`PUT /categories/{categoryId}/container-order`)
 *      by keyboard inside a category, persisted across reloads.
 *   2. `leaveContainer` (`POST /containers/{containerId}/leave`) from a shared
 *      board's sidebar menu, including the server's `last_admin` refusal (409).
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { boardLink, boardMenu, boardsIn, chooseFromMenu, sidebar } from '../e2e/shell.support.ts';

import {
  makeBoard,
  person,
  putAwayWelcomeBoard,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US' });

async function categoryByName(
  api: APIRequestContext,
  workspaceId: string,
  name: string,
): Promise<Schemas['CategoryContainers'] | undefined> {
  const answer = await api.get(`/api/v1/w/${workspaceId}/entry`);
  expect(answer.ok()).toBe(true);
  const entry = (await answer.json()) as Schemas['WorkspaceEntry'];
  return entry.categories.find((one) => one.name === name);
}

async function containerMembers(
  api: APIRequestContext,
  workspaceId: string,
  boardId: string,
): Promise<Schemas['ContainerMember'][]> {
  const answer = await api.get(`/api/v1/w/${workspaceId}/containers/${boardId}/members`);
  expect(answer.ok()).toBe(true);
  return (await answer.json()) as Schemas['ContainerMember'][];
}

/** Makes a category through the dialog, which closes before the server has answered. */
async function createCategory(page: Page, workspaceId: string, name: string): Promise<void> {
  await sidebar(page).getByTestId('new-category').click();
  const dialog = page.getByTestId('category-dialog');
  await dialog.getByLabel('Category name').fill(name);
  const [created] = await Promise.all([
    page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' &&
        response.url().endsWith(`/api/v1/w/${workspaceId}/categories`),
    ),
    dialog.getByRole('button', { name: 'Create', exact: true }).click(),
  ]);
  expect(created.ok()).toBe(true);
  await expect(dialog).toBeHidden();
}

test('reordering boards inside a category calls reorderCategoryContainers and persists', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const reader = person('reorder');
  await register(base, reader);
  const api = await signedIn(base, reader);
  await putAwayWelcomeBoard(api);

  const alpha = await makeBoard(api, { title: 'Reorder Alpha' });
  const beta = await makeBoard(api, { title: 'Reorder Beta' });
  const gamma = await makeBoard(api, { title: 'Reorder Gamma' });
  const { workspaceId } = alpha;

  const context = await browser.newContext({ locale: 'en-US', baseURL: base });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, reader);
  await expect(boardLink(page, 'Reorder Gamma')).toBeVisible();

  // Put all three boards in one category sequentially so each server write settles in order.
  await createCategory(page, workspaceId, 'Sprint');
  const sprint = (await categoryByName(api, workspaceId, 'Sprint'))?.id ?? '';
  expect(sprint).not.toBe('');
  const fileBoard = async (title: string, boardId: string, expected: string[]): Promise<void> => {
    const moved = page.waitForResponse(
      (response) =>
        response.request().method() === 'PUT' &&
        response
          .url()
          .endsWith(`/api/v1/w/${workspaceId}/categories/${sprint}/containers/${boardId}`),
    );
    await chooseFromMenu(page, boardMenu(page, title), `move-to-${sprint}`);
    expect((await moved).ok()).toBe(true);
    await expect.poll(() => boardsIn(page, 'Sprint')).toEqual(expected);
  };
  await fileBoard('Reorder Alpha', alpha.boardId, ['Reorder Alpha']);
  await fileBoard('Reorder Beta', beta.boardId, ['Reorder Alpha', 'Reorder Beta']);
  await fileBoard('Reorder Gamma', gamma.boardId, [
    'Reorder Alpha',
    'Reorder Beta',
    'Reorder Gamma',
  ]);

  // Move Gamma to the top by keyboard and verify the PUT container-order request.
  const reorderResponse = page.waitForResponse(
    (response) =>
      response.request().method() === 'PUT' &&
      response.url().endsWith(`/api/v1/w/${workspaceId}/categories/${sprint}/container-order`),
  );
  await boardLink(page, 'Reorder Gamma').focus();
  await page.keyboard.press('Space');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('Space');

  const response = await reorderResponse;
  expect(response.status()).toBe(200);
  expect(await response.json()).toEqual([gamma.boardId, alpha.boardId, beta.boardId]);
  await expect
    .poll(() => boardsIn(page, 'Sprint'))
    .toEqual(['Reorder Gamma', 'Reorder Alpha', 'Reorder Beta']);

  // Reload and confirm the server and sidebar kept the new order.
  await page.reload();
  await expect
    .poll(() => boardsIn(page, 'Sprint'))
    .toEqual(['Reorder Gamma', 'Reorder Alpha', 'Reorder Beta']);
  expect(
    (await categoryByName(api, workspaceId, 'Sprint'))?.containerMetadata.map(
      (entry) => entry.containerId,
    ),
  ).toEqual([gamma.boardId, alpha.boardId, beta.boardId]);

  await api.dispose();
  await context.close();
  expect(errors).toEqual([]);
});

test('leaving a shared board removes it from the member sidebar and refuses the last admin', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('leave-owner');
  const member = person('leave-member');
  await register(base, owner);
  await register(base, member);
  const ownerApi = await signedIn(base, owner);
  const memberApi = await signedIn(base, member);
  const memberId = ((await (await memberApi.get('/api/v1/users/me')).json()) as Schemas['User']).id;

  const shared = await makeBoard(ownerApi, {
    title: 'Shared Leave Board',
    members: [{ who: member, role: 'editor' }],
  });
  const soloAdmin = await makeBoard(ownerApi, { title: 'Solo Admin Board' });
  const promote = await ownerApi.post(
    `/api/v1/w/${soloAdmin.workspaceId}/containers/${soloAdmin.boardId}/members`,
    { data: { userId: memberId, role: 'admin' } },
  );
  expect(promote.ok()).toBe(true);
  const ownerLeftSolo = await ownerApi.post(
    `/api/v1/w/${soloAdmin.workspaceId}/containers/${soloAdmin.boardId}/leave`,
  );
  expect(ownerLeftSolo.status()).toBe(204);

  const ownerContext = await browser.newContext({ locale: 'en-US', baseURL: base });
  const memberContext = await browser.newContext({ locale: 'en-US', baseURL: base });
  const ownerPage = await ownerContext.newPage();
  const memberPage = await memberContext.newPage();
  const errors = [ownerPage, memberPage].map(watchErrors);

  // The creator does not get a Leave item on their own board.
  await ownerPage.goto('/');
  await signInOnPage(ownerPage, owner);
  await expect(boardLink(ownerPage, 'Shared Leave Board')).toBeVisible();
  await boardMenu(ownerPage, 'Shared Leave Board').click();
  await expect(ownerPage.locator('[data-action="leave"]')).toHaveCount(0);
  await ownerPage.keyboard.press('Escape');

  // The non-owner member leaves the shared board from its sidebar menu.
  await memberPage.goto('/');
  await signInOnPage(memberPage, member);
  await expect(boardLink(memberPage, 'Shared Leave Board')).toBeVisible();
  await boardLink(memberPage, 'Shared Leave Board').click();
  await chooseFromMenu(memberPage, boardMenu(memberPage, 'Shared Leave Board'), 'leave');
  const dialog = memberPage.getByTestId('leave-container-dialog');
  await expect(dialog).toBeVisible();

  const leaveResponse = memberPage.waitForResponse(
    (response) =>
      response.request().method() === 'POST' &&
      response.url().endsWith(`/api/v1/w/${shared.workspaceId}/containers/${shared.boardId}/leave`),
  );
  await dialog.getByTestId('leave-container-confirm').click();
  expect((await leaveResponse).status()).toBe(204);
  await expect(dialog).toBeHidden();
  await expect(boardLink(memberPage, 'Shared Leave Board')).toHaveCount(0);

  // Gone after reload and removed from the server's membership list.
  await memberPage.reload();
  await expect(boardLink(memberPage, 'Solo Admin Board')).toBeVisible();
  await expect(boardLink(memberPage, 'Shared Leave Board')).toHaveCount(0);
  const remaining = await containerMembers(ownerApi, shared.workspaceId, shared.boardId);
  expect(remaining.map((entry) => entry.userId)).not.toContain(memberId);

  // As the sole remaining admin of Solo Admin Board, leaving is refused (409 last_admin).
  await chooseFromMenu(memberPage, boardMenu(memberPage, 'Solo Admin Board'), 'leave');
  await expect(dialog).toBeVisible();
  const refused = memberPage.waitForResponse(
    (response) =>
      response.request().method() === 'POST' &&
      response
        .url()
        .endsWith(`/api/v1/w/${soloAdmin.workspaceId}/containers/${soloAdmin.boardId}/leave`),
  );
  await dialog.getByTestId('leave-container-confirm').click();
  expect((await refused).status()).toBe(409);
  await expect(dialog.getByTestId('leave-container-problem')).toContainText(
    "You are this board's last admin",
  );
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(boardLink(memberPage, 'Solo Admin Board')).toBeVisible();

  await ownerApi.dispose();
  await memberApi.dispose();
  await ownerContext.close();
  await memberContext.close();
  expect(errors.flat()).toEqual([]);
});
