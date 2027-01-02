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
  const answer = await api.get(`/api/v1/w/${workspaceId}/entry`);
  if (!answer.ok()) throw new Error(`the entry read: ${answer.status()} ${await answer.text()}`);
  return filings(await answer.json());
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
 * nothing is missed: `write` is the answer to the write that hides it, `reading` a
 * reading of the list which the page shows and which says the board is hidden. Told of
 * the change by the server, the page reads its list 200 ms later (`live.ts`). It shows a
 * reading begun once its write had set out and ended once that write was answered
 * (`sidebar-writes.ts`), unless a later reading has begun since (`workspace-caches.ts`).
 * One that ends while it still writes it leaves, and reads again as the write ends; one
 * begun before the write is older than it, or may be, and it reads again at once.
 *
 * Which of the two the page had first, the end of a reading or the answer to its write, is
 * not always which of them is heard first here, where they come within a moment of each
 * other. So nothing is judged as a reading ends: the write answered, the page is given its
 * turn (`heardOut`), by which whatever it reads again has begun, and the latest reading
 * begun, if it began once the write had set out and has ended, is then the one it shows.
 */
function hiding(page: Page, workspaceId: string, boardId: string) {
  // What the latest reading begun is to the write, as a wait that runs out says it: there is
  // none; it began before the write set out; it failed, or the page could not be given its
  // turn, and why; it has not ended, or another has begun since; it ended and does not say
  // the board is hidden; it says so.
  type Latest =
    'no-reading' | 'before-write' | `failed: ${string}` | 'in-flight' | 'still-visible' | 'hidden';
  const reads = (request: Request): boolean =>
    request.method() === 'GET' &&
    new URL(request.url()).pathname === `/api/v1/w/${workspaceId}/entry`;
  // `counted` are the readings begun once the write had set out: the page counts its write
  // from there, the hide being this one request for a board that is filed already. `ended`
  // are those answered in full, `last` the latest begun.
  let sent = false;
  let last: Request | undefined;
  const counted = new Set<Request>();
  const ended = new Set<Request>();
  const began = (request: Request): void => {
    sent ||= hides(request, boardId);
    if (!reads(request)) return;
    last = request;
    if (sent) counted.add(request);
  };
  const finished = (request: Request): void => {
    if (reads(request)) ended.add(request);
  };
  page.on('request', began).on('requestfinished', finished);
  const write = page
    .waitForResponse((answer) => hides(answer.request(), boardId), { timeout: 20_000 })
    .then((answer) => {
      expect(answer.status(), 'the answer to the write that hides the board').toBe(204);
    });
  const shown = async (): Promise<Latest> => {
    // What failed is said and not thrown, as that would end the wait: the page may read again,
    // or be given its turn at the next try. A reading that failed never ends.
    let unheard: string | undefined;
    try {
      await heardOut(page);
    } catch (error) {
      unheard = error instanceof Error ? error.message : String(error);
    }
    const reading = last;
    const failure = reading && counted.has(reading) ? reading.failure() : null;
    if (failure !== null) return `failed: ${failure.errorText}`;
    if (unheard !== undefined) return `failed: probe ${unheard}`;
    if (reading === undefined) return 'no-reading';
    if (!counted.has(reading)) return 'before-write';
    if (!ended.has(reading)) return 'in-flight';
    const answer = await reading.response();
    if (!answer?.ok()) throw new Error(`the list read after the write: ${answer?.status()}`);
    const hidden = filed(filings(await answer.json()), boardId)?.hidden === true;
    if (reading !== last) return 'in-flight';
    return hidden ? 'hidden' : 'still-visible';
  };
  const message = 'what the latest reading of the list says of the board, its write answered';
  const reading = write
    .then(() => expect.poll(shown, { message, timeout: 20_000 }).toBe('hidden'))
    .finally(() => page.off('request', began).off('requestfinished', finished));
  return { write, reading };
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

  // Brought back, it is filed and not hidden; hidden from its menu, it stays hidden.
  // Once a reading of its list that the page shows (`hiding`) says the board is hidden,
  // the list shows what the server holds.
  const { write, reading } = hiding(page, workspaceId, boardId);
  await chooseFromMenu(page, boardMenu(page, 'Launch plan'), 'hide');
  await expect
    .poll(async () => filed(await entryOf(api, workspaceId), boardId))
    .toEqual({ containerId: boardId, hidden: true });
  await Promise.all([write, reading]);
  await heardOut(page);
  await expect(boardLink(page, 'Launch plan')).toHaveCount(0);
  await expect(page.locator('[data-problem]')).toHaveCount(0);

  await api.dispose();
  expect(errors).toEqual([]);
});
