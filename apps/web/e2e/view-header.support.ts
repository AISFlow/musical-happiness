/**
 * What the browser tests of a view's header share: its tools and what they open, the view as
 * the in-memory backend has it, and the way each layout offers a tool.
 */
import { expect, test, type JSHandle, type Locator, type Page } from '@playwright/test';

import type { BoardView, BoardViewFields } from '../src/lib/logic/wire.ts';
import type { MemoryBackend } from '../src/lib/state/memory/backend.ts';
import type { Workspace } from '../src/lib/state/workspace.svelte.ts';

import { boardPath, placeOf } from './address.ts';
import { cards, header, tool } from './board-insights.support.ts';

interface Dev {
  backend: MemoryBackend;
  workspace: Workspace;
}

export const menuItem = (page: Page, name: string): Locator =>
  page.getByRole('menuitem', { name, exact: true });
/** A line of the open menu by what it does. */
export const line = (page: Page, action: string): Locator =>
  page.locator(`[role="menuitem"][data-action="${action}"]`);
export const layout = (page: Page): Promise<string | null> =>
  header(page).getAttribute('data-layout');
export const sheet = (page: Page): Locator => page.getByTestId('bottom-sheet');
export const popover = (page: Page): Locator => page.locator('[data-slot="popover-content"]');
export const filterEditor = (page: Page): Locator => page.getByTestId('filter-editor');
export const sortEditor = (page: Page): Locator => page.getByTestId('sort-editor');
export const filterRows = (page: Page): Locator => filterEditor(page).locator('[data-filter-row]');
/** How many conditions, or sorts, the button of a tool says there are. */
export const counted = (page: Page, name: string): Locator =>
  tool(page, name).locator('[data-count]');
export const searchField = (page: Page): Locator =>
  header(page).getByRole('searchbox', { name: 'Search cards' });

/** The rest of the test is about a window that can be made this wide, or a mouse and its keys. */
export const desktopOnly = (): void => {
  test.skip(test.info().project.name !== 'desktop', 'a wide window, a mouse and a keyboard');
};

/** The development handle of the page (`window.fvociDev`), to ask its backend. */
export const dev = (page: Page): Promise<JSHandle<Dev>> =>
  page.evaluateHandle(() => (window as unknown as { fvociDev: Dev }).fvociDev);

export async function open(page: Page, address = '/', view?: string): Promise<void> {
  await page.goto(address);
  await expect(header(page)).toBeVisible();
  if (view !== undefined) await showView(page, view);
}

export const resize = (page: Page, width: number, height = 720): Promise<void> =>
  page.setViewportSize({ width, height });

export const hasLayout = (page: Page, name: 'row' | 'folded'): Promise<void> =>
  expect(header(page)).toHaveAttribute('data-layout', name);

/** Checks that nothing of the header is beyond its edge, and that there is nothing to scroll to. */
export async function spillsNothing(page: Page): Promise<void> {
  const spill = await header(page).evaluate((element) => {
    const edge = element.getBoundingClientRect().right;
    const beyond = [...element.querySelectorAll('a, button, input')].filter(
      (each) => each.getBoundingClientRect().right > edge + 0.5,
    );
    return { scroll: element.scrollWidth - element.clientWidth, beyond: beyond.length };
  });
  expect(spill).toEqual({ scroll: 0, beyond: 0 });
}

/** Checks that these names, of which there is at least one, are shown whole. */
export async function areWhole(names: Locator): Promise<void> {
  const cut = await names.evaluateAll((all) =>
    all.map((name) => name.scrollWidth > name.clientWidth),
  );
  expect(cut).toContain(false);
  expect(cut).not.toContain(true);
}

/** The address of a board of the seed, found by its title. */
export async function boardAddress(page: Page, title: string): Promise<string> {
  const id = await (
    await dev(page)
  ).evaluate(async ({ backend }, wanted) => {
    const [workspace] = await backend.workspaces();
    const boards = await backend.boards(workspace?.id ?? '');
    return boards.find((board) => board.title === wanted)?.id;
  }, title);
  if (!id) throw new Error(`no board called ${title}`);
  return boardPath(id);
}

/** The view the address names, as the backend has it. */
export async function storedView(page: Page): Promise<BoardView> {
  return (await dev(page)).evaluate(async ({ backend }, { boardId, viewId }) => {
    const view = (await backend.views(boardId)).find((each) => each.id === viewId);
    if (!view) throw new Error('the address names no view');
    return view;
  }, placeOf(page.url()));
}

export const fields = async (page: Page): Promise<BoardViewFields> =>
  (await storedView(page)).fields;
/** Waits until the stored view has this title. */
export const isTitled = (page: Page, title: string): Promise<void> =>
  expect.poll(async () => (await storedView(page)).title).toBe(title);
/** Waits until the stored view is grouped by this property. */
export const isGroupedBy = (page: Page, propertyId: string | undefined): Promise<void> =>
  expect.poll(async () => (await fields(page)).groupBy).toBe(propertyId);

/** The properties of the board the address names, by name; their options by label. */
export async function properties(
  page: Page,
): Promise<Record<string, { id: string; type: string; options: Record<string, string> }>> {
  return (await dev(page)).evaluate(async ({ backend }, boardId) => {
    const { cardProperties } = await backend.container(boardId);
    return Object.fromEntries(
      cardProperties.map(({ id, name, type, options }) => [
        name,
        { id, type, options: Object.fromEntries(options.map((one) => [one.label, one.id])) },
      ]),
    );
  }, placeOf(page.url()).boardId);
}

/** Changes the view the address names as the backend, without the screen: for setting a scene. */
export async function patchView(
  page: Page,
  updatedFields: Partial<BoardViewFields>,
): Promise<void> {
  await (
    await dev(page)
  ).evaluate(
    async ({ backend }, { boardId, viewId, patch }) => {
      await backend.patchView(boardId, viewId, patch);
    },
    { ...placeOf(page.url()), patch: { updatedFields } },
  );
}

/**
 * Undoes the last change. A change can be undone once the backend has
 * answered it, and the in-memory one takes its time to answer; a timer of the
 * page set now, for longer than that, rings after the answers of everything
 * that was sent before.
 */
export async function undo(page: Page): Promise<void> {
  await (
    await dev(page)
  ).evaluate(async ({ backend, workspace }) => {
    await new Promise((resolve) => setTimeout(resolve, backend.latency + 20));
    await workspace.undoLast();
  });
}

/** Shows another view of the board, through the list behind the button of the views. */
export async function showView(page: Page, name: string): Promise<void> {
  await tool(page, 'views').click();
  await menuItem(page, name).click();
  await expect(tool(page, 'views')).toHaveText(name);
}

/** The views of the first board of the seed, by title: nobody has moved one. */
export const SEED_VIEWS = ['Gantt', 'Milestones', 'Month calendar', 'Status board', 'Task table'];

/** Those views in another order, each by its place in the first. */
export const reordered = (...places: number[]): string[] =>
  places.map((at) => SEED_VIEWS[at] ?? '');

/** The views in the open list: links to them. */
export const listed = (page: Page): Locator =>
  page.getByRole('menu', { name: 'Views' }).locator('a[role="menuitem"]');

/**
 * Waits until the backend keeps the views of the board the address names in this order, by
 * their places: every one has a place once one of them was moved.
 */
export async function isStored(page: Page, order: string[]): Promise<void> {
  const { boardId } = placeOf(page.url());
  const stored = async (): Promise<(string | undefined)[]> =>
    (await dev(page)).evaluate(async ({ backend }, board) => {
      const views = await backend.views(board);
      if (views.some((view) => view.fields.order === undefined)) return [undefined];
      const by = (view: BoardView): string => `${view.fields.order} ${view.id}`;
      return views.sort((one, other) => (by(one) < by(other) ? -1 : 1)).map((view) => view.title);
    }, boardId);
  await expect.poll(stored).toEqual(order);
}

/** Presses Tab until the element has the focus, a few times at most. */
export async function tabTo(page: Page, target: Locator): Promise<void> {
  for (let press = 0; press < 16; press += 1) {
    if (await target.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press('Tab');
  }
  await expect(target).toBeFocused();
}

/** Opens a tool: by its own button where the row has one, through "…" otherwise. */
export async function openTool(
  page: Page,
  name: 'properties' | 'group' | 'filter' | 'sort',
): Promise<void> {
  if (name === 'filter' || (await layout(page)) === 'row') {
    await tool(page, name).click();
  } else {
    await tool(page, 'more').click();
    await line(page, name).click();
  }
}

/** A line of the list of views that changes the view shown. */
export async function viewCommand(
  page: Page,
  name: 'rename' | 'duplicate' | 'delete',
): Promise<void> {
  await tool(page, 'views').click();
  await line(page, name).click();
}

/** Closes what is open on top: a popover, a menu or a sheet. */
export const closeTop = (page: Page): Promise<void> => page.keyboard.press('Escape');

/** Chooses another property or another condition in a line of the filter. */
export async function change(
  row: Locator,
  part: 'property' | 'condition',
  name: string,
): Promise<void> {
  await row.locator(`[data-slot="filter-${part}"]`).click();
  await menuItem(row.page(), name).click();
}

/** Ticks options of the value of a condition, in a list that stays open. */
export async function tick(page: Page, name: string): Promise<void> {
  await page.getByRole('option', { name }).click();
}

/** Adds a condition to the open filter editor and puts it on a property. */
export async function addCondition(
  page: Page,
  property: string,
  condition?: string,
): Promise<Locator> {
  const before = await filterRows(page).count();
  await filterEditor(page).locator('[data-tool="add-filter"]').click();
  await expect(filterRows(page)).toHaveCount(before + 1);
  const row = filterRows(page).nth(before);
  await change(row, 'property', property);
  await expect(row.locator('[data-slot="filter-property"]')).toContainText(property);
  if (condition !== undefined) {
    await change(row, 'condition', condition);
    await expect(row.locator('[data-slot="filter-condition"]')).toContainText(condition);
  }
  return row;
}

/** The field of a condition on the title. */
export const titleValue = (row: Locator): Locator =>
  row.getByRole('textbox', { name: 'Value for Title' });

export async function type(field: Locator, text: string): Promise<void> {
  await field.fill(text);
  await field.press('Enter');
}

export async function addSort(page: Page, property: string): Promise<void> {
  await sortEditor(page).locator('[data-tool="add-sort"]').click();
  await menuItem(page, property).click();
  await expect(sortEditor(page).locator('[data-sort]').filter({ hasText: property })).toBeVisible();
}

/** The titles of the cards the view shows, top to bottom. */
export const titles = async (page: Page): Promise<string[]> =>
  (await cards(page).allTextContents()).map((text) => text.trim());

/** Waits until the cards stand in this order: each by its title, in whatever else its line shows. */
export const stand = (page: Page, order: string[]): Promise<void> =>
  expect
    .poll(() => titles(page))
    .toEqual(order.map((title): unknown => expect.stringContaining(title)));
