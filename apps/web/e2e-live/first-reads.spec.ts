/**
 * What the page asks the real server once and no more: the session bootstrap
 * snapshot (`getBootstrap`, one request instead of four on signed-in boot and a
 * single 401 with zero fan-out when signed out), the organization the reader
 * administers found among those workspaces, the workspace it enters read in one
 * request with its people, sidebar and lists (`getWorkspaceEntry`) and not list
 * by list, a board it opens read in one request with the people it names
 * (`getBoardSnapshot`) and not read by read with a lookup of the names after,
 * and the visit of a wiki that the reader goes to without a page in the address,
 * told with the page it opens on rather than first without it.
 */
import { expect, test } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signInOnPage,
  signedIn,
  watchErrors,
} from './support.ts';

const LEGACY_BOOT_PATHS = new Set([
  '/api/v1/users/me',
  '/api/v1/users/me/workspaces',
  '/api/v1/users/me/settings',
]);

test.use({ locale: 'en-US' });

interface Visit {
  containerId: string;
  cardId?: string;
}

test('the workspaces are read once, and a wiki is told as visited once, with its page', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('reads-once');
  await register(base, owner);
  // The entry of the workspace brings the ten oldest accounts the reader sees, and the
  // reader: one who came after ten others is on the board, and comes with its snapshot.
  await Promise.all(Array.from({ length: 10 }, (_, at) => register(base, person(`older-${at}`))));
  const helper = person('reads-once-helper');
  await register(base, helper);
  const api = await signedIn(base, owner);
  const idOf = async (who: Parameters<typeof signedIn>[1]): Promise<string> => {
    const theirs = await signedIn(base, who);
    const { id } = (await (await theirs.get('/api/v1/users/me')).json()) as { id: string };
    await theirs.dispose();
    return id;
  };
  const helperId = await idOf(helper);
  const board = await makeBoard(api, {
    title: 'Plans',
    cards: [{ title: 'Kick-off' }],
    members: [{ who: helper, role: 'editor' }],
  });
  const inWorkspace = `/api/v1/w/${board.workspaceId}`;
  const made = await api.post(`${inWorkspace}/wikis`, {
    data: { title: 'Handbook', visibility: 'private' },
  });
  expect(made.ok(), await made.text()).toBe(true);
  const wiki = (await made.json()) as { id: string };
  const written = await api.post(`${inWorkspace}/wikis/${wiki.id}/pages`, {
    data: { title: 'Welcome' },
  });
  expect(written.ok(), await written.text()).toBe(true);
  const firstPage = (await written.json()) as { id: string };

  const context = await browser.newContext({
    baseURL: base,
    storageState: await api.storageState(),
    locale: 'en-US',
  });
  const page = await context.newPage();
  const errors = watchErrors(page);
  const bootstraps: string[] = [];
  const legacyBoot: string[] = [];
  const entered: string[] = [];
  /** What the workspace was read with before its entry, a list each. */
  const listByList = ['users', 'categories', 'boards', 'wikis', 'diaries', 'courses', 'trips'].map(
    (list) => `${inWorkspace}/${list}`,
  );
  const ofBoard: string[] = [];
  /** What the page asked the names of, a request each. */
  const asked: string[][] = [];
  /** Whom the entries of the workspace brought. */
  const brought: string[] = [];
  page.on('response', async (response) => {
    if (new URL(response.url()).pathname !== `${inWorkspace}/entry` || !response.ok()) return;
    const entry = (await response.json()) as { users: { id: string }[] };
    brought.push(...entry.users.map((user) => user.id));
  });
  /** What the board was read with before its snapshot, a read each. */
  const readByRead = [
    `${inWorkspace}/containers/${board.boardId}`,
    `${inWorkspace}/boards/${board.boardId}/views`,
    `${inWorkspace}/boards/${board.boardId}/cards`,
    `${inWorkspace}/containers/${board.boardId}/members`,
    `${inWorkspace}/containers/${board.boardId}/my-permissions`,
  ];
  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    const read = request.method() === 'GET';
    if (read && pathname === '/api/v1/users/me/bootstrap') bootstraps.push(request.url());
    if (read && LEGACY_BOOT_PATHS.has(pathname)) legacyBoot.push(pathname);
    if (read && (pathname === `${inWorkspace}/entry` || listByList.includes(pathname)))
      entered.push(pathname);
    const snapshot = pathname === `${inWorkspace}/boards/${board.boardId}/snapshot`;
    if (read && (snapshot || readByRead.includes(pathname)))
      ofBoard.push(`${request.method()} ${pathname}`);
    if (request.method() === 'POST' && pathname === `${inWorkspace}/users`)
      asked.push(request.postDataJSON() as string[]);
  });
  const visits: Visit[] = [];
  /** Settles once the server has told the reader as being on `pageId`. */
  let toldOn: (pageId: string) => Promise<void> = () => Promise.reject(new Error('no socket'));
  page.on('websocket', (socket) => {
    socket.on('framesent', ({ payload }) => {
      if (typeof payload !== 'string') return;
      const sent = JSON.parse(payload) as { type?: string } & Visit;
      if (sent.type === 'setPresence') visits.push(sent);
    });
    toldOn = (pageId) =>
      socket
        .waitForEvent('framereceived', {
          predicate: ({ payload }) => {
            if (typeof payload !== 'string') return false;
            const told = JSON.parse(payload) as {
              type?: string;
              people?: { cardIds: string[] }[];
            };
            return (
              told.type === 'presenceChanged' &&
              (told.people ?? []).some((one) => one.cardIds.includes(pageId))
            );
          },
        })
        .then(() => undefined);
  });

  // The organization the reader administers is found in a single membership read: the sidebar leads to it.
  const administered = page.waitForResponse((response) =>
    new URL(response.url()).pathname.endsWith('/api/v1/users/me/organizations'),
  );
  await page.goto(boardPath(board, board.viewId));
  await expect(page.getByText('Kick-off')).toBeVisible();
  // The board is read in one request, with the names it carries: none is looked up after.
  const opened = `GET ${inWorkspace}/boards/${board.boardId}/snapshot`;
  expect(ofBoard).toEqual([opened]);
  await expect(page.getByTestId('board-page')).toBeVisible();
  await administered;
  expect(bootstraps).toHaveLength(1);
  expect(legacyBoot).toEqual([]);
  // Read again, at most, as the live connection opens (a resync): by its entry still.
  expect(entered).toContain(`${inWorkspace}/entry`);
  expect(entered.filter((path) => path !== `${inWorkspace}/entry`)).toEqual([]);

  // To the wiki by its address alone: it opens on its first page.
  const onPage = toldOn(firstPage.id);
  await page.getByTestId('sidebar').locator(`li[data-board="${wiki.id}"] > a`).click();
  await expect(page).toHaveURL(`/w/${board.workspaceId}/wikis/${wiki.id}/${firstPage.id}`);
  await onPage;
  const ofWiki = visits.filter((visit) => visit.containerId === wiki.id);
  expect(ofWiki).toEqual([expect.objectContaining({ cardId: firstPage.id })]);

  expect(bootstraps).toHaveLength(1);
  expect(legacyBoot).toEqual([]);
  // Read again, at most, as the live connection opens (a resync): by its snapshot still.
  expect(ofBoard.filter((asked) => asked !== opened)).toEqual([]);
  // A lookup asks only for whom the visit does not hold, so for nobody an entry brought;
  // reading again everyone held (a resync) asks for those too, and is no lookup.
  expect(brought).not.toEqual([]);
  const lookups = asked.filter((ids) => !ids.some((id) => brought.includes(id)));
  expect(lookups).toEqual([]);
  // The helper, on the board, came with its snapshot alone: no entry brought them.
  expect(brought).not.toContain(helperId);
  expect(errors).toEqual([]);
  await context.close();
});

test('logged-out root issues only bootstrap 401 and signed-in reload boots in one bootstrap request', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const reader = person('boot-once');
  await register(base, reader);

  const context = await browser.newContext({ baseURL: base, locale: 'en-US' });
  const page = await context.newPage();
  const errors = watchErrors(page);
  const bootRequests: string[] = [];
  const bootResponses: { path: string; status: number }[] = [];
  const unauthorizedPaths: string[] = [];

  page.on('request', (request) => {
    const { pathname } = new URL(request.url());
    if (
      request.method() === 'GET' &&
      (pathname === '/api/v1/users/me/bootstrap' || LEGACY_BOOT_PATHS.has(pathname))
    ) {
      bootRequests.push(pathname);
    }
  });
  page.on('response', (response) => {
    const { pathname } = new URL(response.url());
    const method = response.request().method();
    if (response.status() === 401) unauthorizedPaths.push(`${method} ${pathname}`);
    if (
      method === 'GET' &&
      (pathname === '/api/v1/users/me/bootstrap' || LEGACY_BOOT_PATHS.has(pathname))
    ) {
      bootResponses.push({ path: pathname, status: response.status() });
    }
  });

  // 1. Logged-out root: only GET /api/v1/users/me/bootstrap returns 401; zero legacy fan-out.
  const optionsReady = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/api/v1/login-options',
  );
  await page.goto('/');
  await expect(page.getByTestId('sign-in-form')).toBeVisible();
  await optionsReady;

  expect(bootRequests).toEqual(['/api/v1/users/me/bootstrap']);
  expect(bootResponses).toEqual([{ path: '/api/v1/users/me/bootstrap', status: 401 }]);
  expect(unauthorizedPaths).toEqual(['GET /api/v1/users/me/bootstrap']);

  // 2. Sign in, then reload: single 200 GET /api/v1/users/me/bootstrap and zero legacy boot calls.
  const signedInOrganizations = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/api/v1/users/me/organizations',
  );
  await signInOnPage(page, reader);
  await signedInOrganizations;
  bootRequests.length = 0;
  bootResponses.length = 0;
  unauthorizedPaths.length = 0;

  const organizationsReady = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/api/v1/users/me/organizations',
  );
  await page.reload();
  await expect(page.getByTestId('app-shell')).toBeVisible();
  await expect(page.getByTestId('sidebar')).toBeVisible();
  await organizationsReady;

  expect(bootRequests).toEqual(['/api/v1/users/me/bootstrap']);
  expect(bootResponses).toEqual([{ path: '/api/v1/users/me/bootstrap', status: 200 }]);
  expect(unauthorizedPaths).toEqual([]);
  expect(errors).toEqual([]);
  await context.close();
});
