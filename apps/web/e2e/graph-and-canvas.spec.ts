/**
 * The knowledge graph of a workspace and the canvas view of a board, on the
 * in-memory backend: the sidebar opens the graph at its own address, the
 * chips narrow it, a search picks a node whose summary opens it; a canvas
 * view draws the cards, a drag moves one and is written to the view (and
 * undone), and a double-click on empty space makes a card. Neither screen is
 * wider than a 390-pixel phone.
 */
import { expect, test, type Page } from '@playwright/test';

import { ON_A_CARD, WORKSPACE } from './address.ts';
import { storedFields } from './gantt.support.ts';
import { dialog, openView, undo } from './kanban.support.ts';
import { openApp, showSidebar } from './shell.support.ts';

const WELCOME = ['Getting started with fvoci', 'Board'] as const;
const GRAPH = new RegExp(`/w/${WORKSPACE}/graph$`);

const nodes = (page: Page) => page.getByTestId('graph-node');
const cards = (page: Page) => page.getByTestId('canvas-card');

/** How much wider than the window the page is: 0 where nothing sticks out. */
async function overflow(page: Page): Promise<number> {
  return page.evaluate(() => {
    const root = document.scrollingElement ?? document.documentElement;
    return root.scrollWidth - root.clientWidth;
  });
}

async function openGraph(page: Page): Promise<void> {
  await openApp(page);
  await showSidebar(page);
  await page.getByTestId('open-graph').click();
  await expect(page).toHaveURL(GRAPH);
  await expect(page.getByTestId('graph-picture')).toBeVisible();
  await expect(nodes(page).first()).toBeAttached();
}

/** A canvas view added to the welcome board, its cards drawn. */
async function openCanvas(page: Page, info: Parameters<typeof openView>[1]): Promise<void> {
  await openView(page, info, ...WELCOME);
  await page.getByTestId('view-header').locator('[data-tool="views"]').click();
  await page.getByRole('menuitem', { name: 'Add canvas view' }).click();
  await expect(page.getByTestId('canvas-surface')).toBeVisible();
  await expect(cards(page).first()).toBeVisible();
}

/** Where a card is drawn on the plane: the offset of its transform, as the browser computes it. */
async function placeOf(page: Page, cardId: string): Promise<string> {
  return page.locator(`[data-canvas-card="${cardId}"]`).evaluate((element) => {
    const matrix = new DOMMatrixReadOnly(getComputedStyle(element).transform);
    return `${String(matrix.e)},${String(matrix.f)}`;
  });
}

/** A point of the canvas below every card, clear of the tools at its top. */
async function emptySpot(page: Page): Promise<{ x: number; y: number }> {
  const surface = await page.getByTestId('canvas-surface').boundingBox();
  if (!surface) throw new Error('the canvas is not drawn');
  const bottoms = await cards(page).evaluateAll((all) =>
    all.map((element) => element.getBoundingClientRect().bottom),
  );
  const lowest = Math.max(...bottoms);
  const bottom = surface.y + surface.height;
  if (bottom - lowest < 40) throw new Error('the canvas has no empty space below its cards');
  return { x: surface.x + surface.width / 2, y: (lowest + bottom) / 2 };
}

test('the sidebar opens the graph, whose chips narrow it and whose search opens a card', async ({
  page,
}) => {
  await openGraph(page);
  const all = await nodes(page).count();
  expect(all).toBeGreaterThan(3);
  await expect(page.getByTestId('graph-filter-all')).toHaveAttribute('aria-checked', 'true');

  // Boards: boards and their cards only.
  await page.getByTestId('graph-filter-boards').click();
  await expect(page.getByTestId('graph-filter-boards')).toHaveAttribute('aria-checked', 'true');
  await expect
    .poll(async () =>
      nodes(page).evaluateAll((all) => all.map((node) => node.getAttribute('data-kind'))),
    )
    .not.toContainEqual(expect.stringMatching(/^(wiki|page|course|unit)$/));
  await page.getByTestId('graph-filter-all').click();
  await expect.poll(() => nodes(page).count()).toBe(all);

  // A search that matches nothing says so; one that does picks the node, whose summary opens it.
  const search = page.getByTestId('graph-search');
  await search.fill('no such node anywhere');
  await search.press('Enter');
  await expect(page.getByTestId('graph-search-none')).toBeVisible();
  await search.fill('open a card');
  await search.press('Enter');
  await expect(page.getByTestId('graph-search-none')).toBeHidden();
  await expect(page.getByTestId('graph-summary-title')).toHaveText('Open a card');
  // Closed, the summary comes back with a press on the node in the picture.
  const picked = await page
    .locator('[data-testid="graph-node"][data-selected]')
    .getAttribute('data-node-id');
  await page.getByRole('button', { name: 'Close summary' }).click();
  await expect(page.getByTestId('graph-summary')).toBeHidden();
  await page.locator(`[data-node-id="${picked ?? ''}"] circle`).click();
  await expect(page.getByTestId('graph-summary-title')).toHaveText('Open a card');
  await page.getByTestId('graph-open').click();
  await expect(page).toHaveURL(ON_A_CARD);
  await expect(dialog(page)).toContainText('Open a card');
});

test('a canvas view draws the cards, and a drag moves one, is kept and is undone', async ({
  page,
}, info) => {
  await openCanvas(page, info);
  const first = cards(page).first();
  const cardId = await first.getAttribute('data-canvas-card');
  if (!cardId) throw new Error('a card without an identifier');
  const before = await placeOf(page, cardId);

  const box = await first.boundingBox();
  if (!box) throw new Error('the card is not drawn');
  await page.mouse.move(box.x + 20, box.y + 20);
  await page.mouse.down();
  await page.mouse.move(box.x + 80, box.y + 140, { steps: 8 });
  await page.mouse.up();
  await expect.poll(() => placeOf(page, cardId)).not.toBe(before);
  // A drag is not a press: the card did not open.
  await expect(page).not.toHaveURL(ON_A_CARD);
  await expect
    .poll(async () => {
      const stored = (await storedFields(page)).canvasPositions;
      return typeof stored === 'object' && stored !== null ? Object.keys(stored) : [];
    })
    .toContain(cardId);

  await undo(page);
  await expect.poll(() => placeOf(page, cardId)).toBe(before);
  // A press that does not move opens the card.
  await first.click();
  await expect(page).toHaveURL(ON_A_CARD);
  await expect(dialog(page)).toBeVisible();
});

test('a double-click on empty space makes a card there and opens it', async ({ page }, info) => {
  await openCanvas(page, info);
  const count = await cards(page).count();
  const empty = await emptySpot(page);
  await page.mouse.dblclick(empty.x, empty.y);
  await expect(page).toHaveURL(ON_A_CARD);
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(cards(page)).toHaveCount(count + 1);
});

test('neither the graph nor a canvas is wider than a phone', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openGraph(page);
  expect(await overflow(page)).toBe(0);
  await openCanvas(page, info);
  expect(await overflow(page)).toBe(0);
  await expect(page.getByTestId('canvas-toolbar')).toBeInViewport();
});
