/**
 * Boards made and changed on the page, on the real server: "Add board"
 * makes the board and its first view in one request, its title and a new
 * view are kept, and a deleted board comes back with undo.
 */
import { expect, test, type APIRequestContext, type Page, type Request } from '@playwright/test';

import { ON_A_VIEW } from '../e2e/address.ts';
import { boardLink, boardMenu, chooseFromMenu, heardOut, sidebar } from '../e2e/shell.support.ts';

import {
  madeABoard,
  person,
  placeOf,
  putAwayWelcomeBoard,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

/** What a category says of a board it files. */
type Filing = Schemas['CategoryContainerMetadata'];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function isFiling(value: unknown): value is Filing {
  return (
    isRecord(value) && typeof value.containerId === 'string' && typeof value.hidden === 'boolean'
  );
}

/**
 * What the categories of a workspace's entry file, as the server answered it: the answer's
 * own values, and an error where it is not an entry.
 */
function filings(entry: unknown): Filing[] {
  const categories = isRecord(entry) ? entry.categories : undefined;
  if (!Array.isArray(categories)) throw new Error('not the entry of a workspace: no categories');
  return categories.flatMap((category: unknown) => {
    const metadata = isRecord(category) ? category.containerMetadata : undefined;
    if (!Array.isArray(metadata) || !metadata.every(isFiling)) {
      throw new Error('not the entry of a workspace: a category that does not say what it files');
    }
    return metadata;
  });
}

/** Where an entry files a board, and whether hidden: nothing where it files it nowhere. */
function filed(entry: readonly Filing[], boardId: string): Filing | undefined {
  return entry.find((filing) => filing.containerId === boardId);
}

async function entryOf(api: APIRequestContext, workspaceId: string): Promise<Filing[]> {
  return filings(await (await api.get(`/api/v1/w/${workspaceId}/entry`)).json());
}

/** Whether `request` is the write that hides a board in the category that files it. */
function hides(request: Request, boardId: string): boolean {
  const filing = new RegExp(`/categories/[^/]+/containers/${boardId}$`);
  if (request.method() !== 'PUT' || !filing.test(new URL(request.url()).pathname)) return false;
  const sent: unknown = request.postDataJSON();
  return isRecord(sent) && sent.hidden === true;
}

async function views(
  api: APIRequestContext,
  { workspaceId, boardId }: { workspaceId: string; boardId: string },
): Promise<Schemas['Block'][]> {
  const answer = await api.get(`/api/v1/w/${workspaceId}/boards/${boardId}/views`);
  expect(answer.ok()).toBe(true);
  return (await answer.json()) as Schemas['Block'][];
}

/**
 * What a board hidden from its menu is waited for by, listened for from now on so that
 * neither is missed. Two writes to one address file the board first and then hide it
 * (`write` is the second). The page reads its list again when the server tells it of its
 * own change, but a reading answered while it still writes is left, to be read once more
 * when the write has ended (`sidebar-writes.ts`): so `readAgain` is a reading that ended
 * after that write did, which says the board is hidden. Both are known by the end of
 * their requests, which the test hears of in the order the page does.
 */
function hiding(page: Page, workspaceId: string, boardId: string) {
  // Set as the test hears that the write ended, not a turn later: the reading that ends
  // next finds it set however close behind it is heard.
  let written = false;
  const write = page
    .waitForEvent('requestfinished', (request) => {
      written ||= hides(request, boardId);
      return written;
    })
    .then(async (request) => {
      expect((await request.response())?.ok()).toBe(true);
    });
  const readAgain = page.waitForEvent('requestfinished', {
    predicate: async (request) => {
      if (!written || request.method() !== 'GET') return false;
      if (new URL(request.url()).pathname !== `/api/v1/w/${workspaceId}/entry`) return false;
      const answer = await request.response();
      return answer !== null && filed(filings(await answer.json()), boardId)?.hidden === true;
    },
    timeout: 20_000,
  });
  return { write, readAgain };
}

test('a board is made with its first view, changed, deleted and brought back', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('maker');
  await register(base, owner);
  const api = await signedIn(base, owner);
  // The board made here is the one board: deleted, there is none to show in its place.
  await putAwayWelcomeBoard(api);

  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, owner);

  // "Add board", an empty one: the board, its "Status", "Assignee" and "Due date", and a
  // kanban grouped by its "Status", made together by the server.
  const made = page.waitForResponse(madeABoard);
  await sidebar(page).getByTestId('add-board').click();
  await page.getByTestId('template-picker').getByTestId('empty-board').click();
  await made;
  await expect(page).toHaveURL(ON_A_VIEW);
  const { workspaceId, boardId, viewId } = placeOf(page.url());
  const board = (await (
    await api.get(`/api/v1/w/${workspaceId}/containers/${boardId}`)
  ).json()) as Schemas['Container'];
  const status = board.cardProperties.find((template) => template.type === 'select');
  expect(status?.name).toBe('Status');
  const [first, ...others] = await views(api, { workspaceId, boardId });
  expect(others).toEqual([]);
  expect(first).toMatchObject({ id: viewId, title: 'Board view' });
  expect(first?.fields).toMatchObject({ viewType: 'board', groupBy: status?.id });
  // Filed under the reader's default category by the server.
  expect(filed(await entryOf(api, workspaceId), boardId)).toBeDefined();

  // Its title.
  const title = page.getByTestId('top-bar').getByTestId('board-title');
  await title.fill('Launch plan');
  await title.press('Enter');
  await expect(boardLink(page, 'Launch plan')).toBeVisible();
  await expect
    .poll(
      async () =>
        (
          (await (
            await api.get(`/api/v1/w/${workspaceId}/containers/${boardId}`)
          ).json()) as Schemas['Container']
        ).title,
    )
    .toBe('Launch plan');

  // A second view.
  await page.getByTestId('view-header').locator('[data-tool="views"]').click();
  await page.getByRole('menuitem', { name: 'Add table view' }).click();
  await expect(page).not.toHaveURL(new RegExp(`/${viewId}$`));
  await expect
    .poll(async () =>
      (await views(api, { workspaceId, boardId })).map((view) => view.fields.viewType).sort(),
    )
    .toEqual(['board', 'table']);
  // The address keeps the view chosen: a reload shows it again.
  const header = page.getByTestId('view-header');
  await expect(header.locator('[data-tool="views"]')).toHaveText('Table view');
  await page.reload();
  await expect(header.locator('[data-tool="views"]')).toHaveText('Table view');
  await expect(page.getByTestId('table-view')).toBeVisible();

  // Deleted: gone from the server; undo brings it back.
  await chooseFromMenu(page, boardMenu(page, 'Launch plan'), 'delete');
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete', exact: true }).click();
  await expect(boardLink(page, 'Launch plan')).toHaveCount(0);
  await expect
    .poll(async () => (await api.get(`/api/v1/w/${workspaceId}/containers/${boardId}`)).status())
    .toBe(404);
  await expect(page.getByTestId('not-found')).toBeVisible();
  await page.getByTestId('undo').click();
  await expect(boardLink(page, 'Launch plan')).toBeVisible();
  // The page, which showed it as gone, shows it again.
  await expect(title).toHaveValue('Launch plan');
  await expect(page.getByTestId('not-found')).toHaveCount(0);
  expect((await api.get(`/api/v1/w/${workspaceId}/containers/${boardId}`)).status()).toBe(200);
  expect(await views(api, { workspaceId, boardId })).toHaveLength(2);

  // Brought back, it is filed nowhere; hidden, it is filed first and stays hidden.
  // The page, told of its own change by the server, reads its list again: once a reading
  // answered after its write says the board is hidden, the list shows what the server holds.
  const { write, readAgain } = hiding(page, workspaceId, boardId);
  await Promise.all([write, chooseFromMenu(page, boardMenu(page, 'Launch plan'), 'hide')]);
  await expect
    .poll(async () => filed(await entryOf(api, workspaceId), boardId))
    .toEqual({ containerId: boardId, hidden: true });
  await readAgain;
  await heardOut(page);
  await expect(boardLink(page, 'Launch plan')).toHaveCount(0);
  await expect(page.locator('[data-problem]')).toHaveCount(0);

  await api.dispose();
  expect(errors).toEqual([]);
});
