/**
 * A canvas of 400 cards, of which only those near sight are made and the rest painted: a
 * painted card is opened, moved, selected with others and joined as any, and the Tab key goes
 * through them all in their order, on the in-memory backend.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Page } from '@playwright/test';

import { boardPath, ON_A_CARD, viewIdOf } from './address.ts';
import { storedFields, type Backend, type Dev } from './gantt.support.ts';
import { dialog, Finger, fitPane, nextFrame, paneOf, undo } from './kanban.support.ts';

const MANY = 400;
const ACROSS = 20;
const [WIDTH, HEIGHT] = [252, 108];
/** From the middle of a card to where the gaps around it cross. */
const away = { x: WIDTH / 2, y: HEIGHT / 2 };

const cards = (page: Page) => page.locator('[data-canvas-card]');
const surface = (page: Page) => page.getByTestId('canvas-surface');

/** The canvas shown, its cards in rows of twenty: their names in the order of Tab. */
async function openMany(page: Page, info: Parameters<typeof paneOf>[0]): Promise<string[]> {
  await page.goto('/');
  await expect(page.getByTestId('board-page')).toBeVisible();
  await fitPane(page, paneOf(info));
  const made = await page.evaluate(
    async ([count, across, width, height]) => {
      const { backend } = (window as unknown as { fvociDev: { backend: Backend } }).fvociDev;
      backend.latency = 0;
      const boards = await backend.boards((await backend.workspaces())[0]?.id ?? '');
      const boardId = boards.find((board) => board.title === 'Content calendar')?.id ?? '';
      const canvasPositions: Record<string, { x: number; y: number }> = {};
      for (let at = 0; at < count; at += 1) {
        const { id } = await backend.createCard(boardId, { title: `Card ${String(at)}` });
        canvasPositions[id] = { x: (at % across) * width, y: Math.floor(at / across) * height };
      }
      const filter = {
        operation: 'and',
        filters: [{ propertyId: 'title', condition: 'startsWith', values: ['Card '] }],
      };
      const view = await backend.createView(boardId, {
        title: 'Many',
        fields: { viewType: 'canvas', canvasPositions, filter, sort: [] },
      });
      return { boardId, viewId: view.id, ids: Object.keys(canvasPositions) };
    },
    [MANY, ACROSS, WIDTH, HEIGHT] as const,
  );
  await page.evaluate(
    (address) => {
      history.pushState(null, '', address);
      window.dispatchEvent(new PopStateEvent('popstate'));
    },
    boardPath(made.boardId, made.viewId),
  );
  await expect(page.getByTestId('canvas-picture')).toBeVisible();
  return made.ids;
}

/** Where on the screen the middle of card `at` is, made or not, and `aside` of it on the plane. */
async function spotOf(page: Page, at: number, aside = { x: 0, y: 0 }) {
  const seen = await surface(page).evaluate((element) => {
    const { x, y } = element.getBoundingClientRect();
    const [left = 0, top = 0] = element.style.backgroundPosition.split(' ').map(parseFloat);
    return { x: x + left, y: y + top, zoom: Number(element.dataset.zoom) };
  });
  return {
    x: seen.x + ((at % ACROSS) * WIDTH + 110 + aside.x) * seen.zoom,
    y: seen.y + (Math.floor(at / ACROSS) * HEIGHT + 38 + aside.y) * seen.zoom,
  };
}

type Spot = { x: number; y: number };

/** Presses at `from` and lets go at `to`, after what is `held` there is done. */
async function drag(page: Page, from: Spot, to: Spot, held?: () => Promise<void>) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 8 });
  await held?.();
  await page.mouse.up();
}

/** The cards that lie elsewhere than they were put. */
async function moved(page: Page, ids: readonly string[]): Promise<number[]> {
  const places = (await storedFields(page)).canvasPositions as Record<string, { x: number }>;
  return ids.flatMap((id, at) => (places[id]?.x === (at % ACROSS) * WIDTH ? [] : [at]));
}

test('a painted card is opened, moved, selected with others and joined as any', async ({
  page,
}, info) => {
  const ids = await openMany(page, info);
  // All of them are in sight, far too many to be made: the first and the last are, for Tab.
  await expect(cards(page)).toHaveCount(2);
  const one = await spotOf(page, 212);
  await page.mouse.move(one.x, one.y);
  await expect(page.locator(`[data-canvas-card="${ids[212] ?? ''}"]`)).toBeVisible();
  await drag(page, one, { x: one.x + 30, y: one.y });
  await expect.poll(() => moved(page, ids)).toEqual([212]);
  await undo(page);
  await expect.poll(() => moved(page, ids)).toEqual([]);

  // Nine selected by a rectangle around them, none of them made: one is dragged, all move.
  await page.getByTestId('canvas-marquee').click();
  await drag(
    page,
    await spotOf(page, 205, { x: -away.x, y: -away.y }),
    await spotOf(page, 247, away),
  );
  await expect(page.getByTestId('canvas-selection')).toBeVisible();
  const other = await spotOf(page, 226);
  await drag(page, other, { x: other.x + 30, y: other.y });
  const nine = [205, 206, 207, 225, 226, 227, 245, 246, 247];
  await expect.poll(() => moved(page, ids)).toEqual(nine);
  await undo(page);
  await expect.poll(() => moved(page, ids)).toEqual([]);
  // A press on an empty place lets go of them all.
  const between = await spotOf(page, 212, away);
  await page.mouse.click(between.x, between.y);
  await expect(page.getByTestId('canvas-selection')).toBeHidden();
  await page.getByTestId('canvas-marquee').click();

  // A finger comes from nowhere: its first touch opens a painted card.
  await page.mouse.move(other.x, other.y);
  for (let step = 0; step < 5; step += 1) await page.getByTestId('canvas-zoom-in').click();
  const title = await spotOf(page, 208, { x: -60, y: -20 });
  if (info.project.use.hasTouch) await page.touchscreen.tap(title.x, title.y);
  else await page.mouse.click(title.x, title.y);
  await expect(page).toHaveURL(ON_A_CARD);
  await expect(dialog(page)).toContainText('Card 208');
});

test('an arrow let go over a painted card leads to it, and over a control to nothing', async ({
  page,
}, info) => {
  const ids = await openMany(page, info);
  const middle = await spotOf(page, 210);
  await page.mouse.move(middle.x, middle.y);
  for (let step = 0; step < 5; step += 1) await page.getByTestId('canvas-zoom-in').click();
  const draw = async (to: Spot, held?: () => Promise<void>) => {
    const from = await spotOf(page, 189, { x: 110, y: 0 });
    await page.mouse.move(from.x - 8, from.y);
    await drag(page, from, to, held);
  };
  // Cards lie under the buttons too, where nobody sees them.
  const control = await page.getByTestId('canvas-zoom-in').boundingBox();
  const button = { x: (control?.x ?? 0) + 8, y: (control?.y ?? 0) + 8 };
  await draw(button);
  await draw(await spotOf(page, 231));
  const edges = async () => {
    const { canvasEdges = {} } = await storedFields(page);
    return Object.values(canvasEdges as Record<string, unknown>);
  };
  const first = { from: ids[189], to: ids[231], toEnd: 'arrow' };
  await expect.poll(edges).toEqual([first]);

  // Nearer, the cards in sight are made, and Svelte Flow leads an arrow to a handle within
  // its reach of the pointer: one is brought under the button, a handle of it beside that.
  // The plane is taken where two gaps cross by the card the arrows leave: in sight at any width.
  while (Number(await surface(page).getAttribute('data-zoom')) < 1) {
    await page.getByTestId('canvas-zoom-in').click();
  }
  const [beside, bare] = [
    await spotOf(page, 229, { x: 0, y: -18 }),
    await spotOf(page, 189, { x: 126, y: 54 }),
  ];
  const onPlane = ({ x, y }: Spot) =>
    document.elementFromPoint(x, y)?.matches('.svelte-flow__pane');
  expect(await page.evaluate(onPlane, bare)).toBe(true);
  await drag(page, bare, { x: bare.x + button.x - beside.x, y: bare.y + button.y - beside.y });
  const handle = (at: number, of: string) =>
    page.locator(`.svelte-flow__node[data-id="${ids[at] ?? ''}"] .svelte-flow__handle.${of}`);
  await draw(button, () =>
    expect(async () => {
      await page.mouse.move(button.x + 1, button.y);
      await page.mouse.move(button.x, button.y);
      expect(await handle(229, 'valid').count()).toBe(1);
    }).toPass({ timeout: 5_000 }),
  );
  await draw(await spotOf(page, 209));
  await expect.poll(edges).toEqual([first, { ...first, to: ids[209] }]);
  // Two handles clicked one after the other are joined as well: no arrow is let go there.
  await handle(189, 'right').click();
  await handle(190, 'left').click();
  await expect.poll(edges).toEqual([first, { ...first, to: ids[209] }, { ...first, to: ids[190] }]);
});

test('a painted card is dragged where the plane came to lie under a pointer at rest', async ({
  page,
}, info) => {
  test.skip(info.project.use.hasTouch === true, 'a mouse rests on the canvas, a finger does not');
  const ids = await openMany(page, info);
  // Over a card five rows above it, until the wheel has moved the plane by that.
  const rest = await spotOf(page, 112);
  await page.mouse.move(rest.x, rest.y);
  await page.mouse.wheel(0, Math.round((await spotOf(page, 212)).y - rest.y));
  await expect.poll(async () => Math.abs((await spotOf(page, 212)).y - rest.y)).toBeLessThan(1);
  await page.mouse.down();
  await page.mouse.move(rest.x + 30, rest.y, { steps: 8 });
  await page.mouse.up();
  await expect.poll(() => moved(page, ids)).toEqual([212]);
});

test('a finger drags a painted card with its first touch, and a rectangle cut short is over', async ({
  page,
}, info) => {
  test.skip(!info.project.use.hasTouch, 'this screen has no touch');
  const finger = await Finger.on(page);
  const ids = await openMany(page, info);
  const one = await spotOf(page, 212);
  await finger.down(one);
  await finger.move({ x: one.x + 40, y: one.y });
  await finger.up();
  await expect.poll(() => moved(page, ids)).toEqual([212]);

  await page.getByTestId('canvas-marquee').click();
  const bare = await spotOf(page, 205, { x: -away.x, y: -away.y });
  // Cut short before it is drawn, it is over as well: a pointer not pressed draws none.
  await finger.down(bare);
  await finger.cancel();
  await page.mouse.move(bare.x + 40, bare.y + 40, { steps: 4 });
  await expect(page.locator('.svelte-flow__selection')).toBeHidden();
  await finger.down(bare);
  await finger.move(await spotOf(page, 247, away));
  await expect(page.locator('.svelte-flow__selection')).toBeVisible();
  await finger.cancel();
  await expect(page.locator('.svelte-flow__selection')).toBeHidden();
  // What it had selected so far stays, and moves with one of them.
  const other = await spotOf(page, 226);
  await finger.down(other);
  await finger.move({ x: other.x + 40, y: other.y });
  await finger.up();
  await expect
    .poll(() => moved(page, ids))
    .toEqual([205, 206, 207, 212, 225, 226, 227, 245, 246, 247]);
});

test('a finger that comes down on a painted card is told to the card it makes there', async ({
  page,
}, info) => {
  test.skip(!info.project.use.hasTouch, 'this screen has no touch');
  const ids = await openMany(page, info);
  const card = page.locator(`[data-canvas-card="${ids[230]}"]`);
  await expect(card).toHaveCount(0);
  // Kept in the page and asked for: an event that never comes is then named as missing.
  await page.evaluate((id) => {
    const told: string[] = [];
    Object.assign(window, { told });
    const tell = ({ type, target }: Event): void => {
      if (target instanceof Element && target.closest(`[data-canvas-card="${id}"]`))
        told.push(type);
    };
    for (const type of ['touchstart', 'touchend', 'click']) addEventListener(type, tell, true);
  }, ids[230]);
  const at = await spotOf(page, 230, { x: -60, y: -20 });
  await page.touchscreen.tap(at.x, at.y);
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { told: string[] }).told))
    .toEqual(['touchstart', 'touchend', 'click']);
  await expect(dialog(page)).toContainText('Card 230');
});

test('Tab goes from card to card in their order, each made as it comes, in sight', async ({
  page,
}, info) => {
  const ids = await openMany(page, info);
  while (Number(await surface(page).getAttribute('data-zoom')) < 1) {
    await page.getByTestId('canvas-zoom-in').click();
  }
  await expect.poll(() => cards(page).count()).toBeGreaterThan(4);
  expect(await cards(page).count()).toBeLessThan(MANY / 4);
  await surface(page).focus();
  const focused = () =>
    page.evaluate(() => {
      const card = document.activeElement as HTMLElement;
      const outer = document
        .querySelector('[data-testid="canvas-surface"]')
        ?.getBoundingClientRect();
      const box = card.getBoundingClientRect();
      const isSeen =
        outer &&
        box.left >= outer.left &&
        box.right <= outer.right &&
        box.top >= outer.top &&
        box.bottom <= outer.bottom;
      return `${card.dataset.canvasCard ?? 'lost'} ${String(isSeen)}`;
    });
  // The last of them were not made as the first got the focus: at most six across are.
  expect(
    await cards(page).evaluateAll((all) => all.map((one) => one.dataset.canvasCard)),
  ).not.toContain(ids[7]);
  for (const id of ids.slice(0, 8)) {
    await page.keyboard.press('Tab');
    await expect.poll(focused).toBe(`${id} true`);
  }
  await page.keyboard.press('Shift+Tab');
  await expect.poll(focused).toBe(`${ids[6] ?? ''} true`);
  // Moved far out of sight, the card keeps the focus: once the frame it was brought in by is over.
  await nextFrame(page);
  await page.locator('.svelte-flow__pane').dispatchEvent('wheel', { deltaY: 2400 });
  await expect(page.locator(`[data-canvas-card="${ids[6] ?? ''}"]`)).not.toBeInViewport();
  await expect.poll(focused).toBe(`${ids[6] ?? ''} false`);
});

test('a picture saved of the canvas names the page of a reference that was never in sight', async ({
  page,
}, info) => {
  await openMany(page, info);
  await page.evaluate(
    async ([viewId, below]) => {
      interface Wikis extends Backend {
        wiki: {
          createWiki(workspaceId: string, draft: { title: string }): Promise<{ id: string }>;
          createPage(wikiId: string, draft: { title: string }): Promise<{ id: string }>;
        };
        patchView(boardId: string, viewId: string, patch: Record<string, unknown>): Promise<void>;
      }
      const { backend, workspace } = (
        window as unknown as { fvociDev: { backend: Wikis; workspace: Dev['workspace'] } }
      ).fvociDev;
      const { id: wikiId } = await backend.wiki.createWiki(
        (await backend.workspaces())[0]?.id ?? '',
        { title: 'Notes' },
      );
      // Far under the cards. Tab goes to the last from outside, which is made therefore.
      const canvasItems: Record<string, unknown> = {};
      for (const title of ['Far off page', 'The last page']) {
        const { id: targetId } = await backend.wiki.createPage(wikiId, { title });
        const place = { x: 0, y: below, width: 280, height: 150 };
        canvasItems[`i_${targetId}`] = {
          kind: 'reference',
          targetKind: 'wiki',
          targetId,
          ...place,
        };
      }
      const { boardId } = workspace.board;
      await backend.patchView(boardId, viewId, { updatedFields: { canvasItems } });
    },
    [viewIdOf(page.url()), 200 * HEIGHT] as const,
  );
  const reference = page.locator('.svelte-flow__node-reference');
  await expect(reference).toHaveCount(1);
  await expect(reference).toContainText('The last page');
  await page.getByTestId('canvas-save-picture').click();
  const coming = page.waitForEvent('download');
  await page.getByRole('menuitem', { name: /SVG/ }).click();
  const copy = info.outputPath('canvas.svg');
  await (await coming).saveAs(copy);
  expect(await readFile(copy, 'utf8')).toContain('>Far off page<');
});
