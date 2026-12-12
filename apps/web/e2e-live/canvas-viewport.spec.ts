/**
 * Where a canvas view is looked at from, on the real server: each reader's
 * own, kept by their device. Two editors of one board pan and zoom its
 * canvas, each in a browser of their own: the view the server stores holds
 * no viewport, neither's canvas opens or moves where the other's is, and
 * each, reloading right after a last look, finds the canvas where they left
 * it (to the pixel the device keeps, at the zoom it was drawn with).
 */
import { expect, test, type Browser, type Page } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  type Person,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

interface Look {
  zoom: number;
  x: number;
  y: number;
}

/** Where the plane is looked at from, as the surface draws it: its zoom, and where its dots start. */
function lookOf(page: Page): Promise<Look> {
  return page.getByTestId('canvas-surface').evaluate((surface) => {
    const [x = Number.NaN, y = Number.NaN] = (surface as HTMLElement).style.backgroundPosition
      .split(' ')
      .map((part) => Number.parseFloat(part));
    return { zoom: Number(surface.getAttribute('data-zoom')), x, y };
  });
}

/** A look as the device keeps it (canvas.ts `viewportOf`): whole pixels, the zoom as drawn. */
function asKept({ zoom, x, y }: Look): Look {
  return { zoom, x: Math.round(x), y: Math.round(y) };
}

/**
 * `who`, signed in in a browser of their own, on the canvas at `path` with
 * its cards drawn, and what the page threw or had refused, watched from
 * before it loaded (errors.support.ts).
 */
async function onCanvas(
  browser: Browser,
  path: string,
  who: Person,
): Promise<{ page: Page; errors: string[] }> {
  const page = await (await browser.newContext({ locale: 'en-US' })).newPage();
  const errors = watchErrors(page);
  await page.goto(path);
  await signInOnPage(page, who);
  await expect(page.getByTestId('canvas-surface')).toBeVisible();
  await expect(page.getByTestId('canvas-card').first()).toBeVisible();
  return { page, errors };
}

/**
 * Zooms with the buttons, `zooms` times in (out where it is less than nought), then
 * moves the plane by `dx`, `dy` with the wheel: where it is looked at from then.
 */
async function lookAround(page: Page, zooms: number, dx: number, dy: number): Promise<Look> {
  const button = page.getByTestId(zooms > 0 ? 'canvas-zoom-in' : 'canvas-zoom-out');
  for (let step = 0; step < Math.abs(zooms); step += 1) await button.click();
  const zoomed = await lookOf(page);
  const box = await page.getByTestId('canvas-surface').boundingBox();
  if (!box) throw new Error('the canvas has no box');
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(dx, dy);
  await expect.poll(() => lookOf(page)).not.toEqual(zoomed);
  return lookOf(page);
}

test('two editors look at one canvas each from where they left it, and the view keeps neither', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('planner');
  const helper = person('helper');
  for (const who of [owner, helper]) await register(base, who);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: 'Plane',
    cards: [{ title: 'First' }, { title: 'Second' }, { title: 'Third' }],
    members: [{ who: helper, role: 'editor' }],
  });
  const viewPath = `/api/v1/w/${board.workspaceId}/boards/${board.boardId}/views`;
  const { view } = (await (
    await api.post(viewPath, { data: { title: 'Canvas', viewType: 'canvas' } })
  ).json()) as Schemas['BoardViewWrite'];
  const storedFields = async () =>
    ((await (await api.get(`${viewPath}/${view.id}`)).json()) as Schemas['Block']).fields;
  const path = boardPath(board, view.id);

  const { page: mine, errors: myErrors } = await onCanvas(browser, path, owner);
  const myFirst = await lookOf(mine);
  const myLook = await lookAround(mine, 3, 120, 80);
  expect(myLook).not.toEqual(myFirst);
  // Kept on this device as it moves, for the owner signed in here and the view; nothing of
  // it goes to the board.
  const ownerId = ((await (await api.get('/api/v1/users/me')).json()) as Schemas['User']).id;
  const kept = await mine.evaluate(
    ([reader, id]) => [
      localStorage.getItem('fvoci:view:reader'),
      localStorage.getItem(`fvoci:view:${reader}:canvas-viewport:${id}`),
    ],
    [ownerId, view.id],
  );
  expect(kept[0]).toBe(ownerId);
  expect(JSON.parse(kept[1] ?? 'null')).toEqual(asKept(myLook));

  // The other editor's canvas opens where it opens on their device, not where the owner
  // looks from; their own look moves nothing on the owner's screen.
  const { page: theirs, errors: theirErrors } = await onCanvas(browser, path, helper);
  expect(await lookOf(theirs)).not.toEqual(asKept(myLook));
  const theirLook = await lookAround(theirs, -2, -60, 40);
  expect(theirLook).not.toEqual(myLook);
  expect(await lookOf(mine)).toEqual(myLook);
  expect(await storedFields()).not.toHaveProperty('canvasViewport');

  // Each reloads right after a last look, and finds their own.
  const myLast = await lookAround(mine, 1, 30, 0);
  const theirLast = await lookAround(theirs, -1, 0, -30);
  await Promise.all([mine.reload(), theirs.reload()]);
  for (const page of [mine, theirs]) {
    await expect(page.getByTestId('canvas-card').first()).toBeVisible();
  }
  await expect.poll(() => lookOf(mine)).toEqual(asKept(myLast));
  await expect.poll(() => lookOf(theirs)).toEqual(asKept(theirLast));
  expect(await storedFields()).not.toHaveProperty('canvasViewport');

  for (const page of [mine, theirs]) await page.context().close();
  await api.dispose();
  expect([...myErrors, ...theirErrors]).toEqual([]);
});
