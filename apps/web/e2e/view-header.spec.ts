/**
 * The header of a view, on the app with its in-memory backend: the whole row
 * and the folded one, the views and what is done to them, the properties a
 * view shows, grouping, the filter, the sort, and search.
 *
 * The three projects are the three stages of a page. Unless a test says
 * otherwise it runs in all of them, and reaches each tool the way that
 * layout offers it: by its own button in the whole row, through "…" in the
 * folded one.
 *
 * The seed is the same on every load. The first board of the sidebar is
 * "Project schedule": six cards, the views "Gantt" (first in the list),
 * "Milestones", "Month calendar", "Status board" (a board) and "Task table"
 * (a table without grouping, where the cards are a plain list; the tests that
 * count and order cards use it).
 */
import { mkdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { expect, test, type JSHandle, type Locator, type Page } from '@playwright/test';
import { boardPath, placeOf } from './address.ts';
import { screensDir } from './screens.ts';

interface StoredView {
  id: string;
  title: string;
  fields: {
    viewType: string;
    groupBy?: string;
    shownProperties: string[];
    visibleGroups: string[];
    hiddenGroups: string[];
    sort: { propertyId: string; reversed: boolean }[];
    filter: { operation: string; filters: unknown[] };
    columnWidths: Record<string, number>;
    /** Its place among the board's views, once one of them was moved. */
    order?: string;
  };
}

interface Dev {
  backend: {
    workspaces: () => Promise<{ id: string }[]>;
    boards: (workspaceId: string) => Promise<{ id: string; title: string }[]>;
    container: (containerId: string) => Promise<{
      cardProperties: {
        id: string;
        name: string;
        type: string;
        options: { id: string; label: string }[];
      }[];
    }>;
    views: (boardId: string) => Promise<StoredView[]>;
    patchView: (boardId: string, viewId: string, patch: object) => Promise<unknown>;
    deleteView: (boardId: string, viewId: string) => Promise<void>;
    /** How long it takes to answer, in milliseconds. */
    latency: number;
  };
  workspace: { undoLast: () => Promise<void> };
}

const header = (page: Page): Locator => page.getByTestId('view-header');
const tool = (page: Page, name: string): Locator => header(page).locator(`[data-tool="${name}"]`);
const cards = (page: Page): Locator => page.locator('[data-card]');
const layout = (page: Page): Promise<string | null> => header(page).getAttribute('data-layout');

/** The development handle of the page (`window.fvociDev`), to ask its backend. */
const dev = (page: Page): Promise<JSHandle<Dev>> =>
  page.evaluateHandle(() => (window as unknown as { fvociDev: Dev }).fvociDev);

async function open(page: Page, address = '/'): Promise<void> {
  await page.goto(address);
  await expect(header(page)).toBeVisible();
}

const resize = (page: Page, width: number, height: number): Promise<void> =>
  page.setViewportSize({ width, height });

const hasLayout = (page: Page, name: 'row' | 'folded'): Promise<void> =>
  expect(header(page)).toHaveAttribute('data-layout', name);

/** Makes the window as wide as gives the pane this width, whatever the sidebar takes. */
async function setPaneWidth(page: Page, width: number): Promise<void> {
  const size = page.viewportSize();
  if (!size) throw new Error('no viewport');
  const pane = (): Promise<number> =>
    header(page).evaluate((element) => element.getBoundingClientRect().width);
  await resize(page, Math.round(size.width + width - (await pane())), size.height);
  await expect.poll(pane).toBe(width);
}

/** Checks that nothing of the header is beyond its edge, and that there is nothing to scroll to. */
async function spillsNothing(page: Page): Promise<void> {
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
async function areWhole(names: Locator): Promise<void> {
  const cut = await names.evaluateAll((all) =>
    all.map((name) => name.scrollWidth > name.clientWidth),
  );
  expect(cut).toContain(false);
  expect(cut).not.toContain(true);
}

/** The address of a board of the seed, found by its title. */
async function boardAddress(page: Page, title: string): Promise<string> {
  const handle = await dev(page);
  const id = await handle.evaluate(async ({ backend }, wanted) => {
    const [workspace] = await backend.workspaces();
    if (!workspace) throw new Error('no workspace');
    return (await backend.boards(workspace.id)).find((board) => board.title === wanted)?.id;
  }, title);
  if (!id) throw new Error(`no board called ${title}`);
  return boardPath(id);
}

/** The view the address names, as the backend has it. */
async function storedView(page: Page): Promise<StoredView> {
  return (await dev(page)).evaluate(async ({ backend }, { boardId, viewId }) => {
    const view = (await backend.views(boardId)).find((each) => each.id === viewId);
    if (!view) throw new Error('the address names no view');
    return view;
  }, placeOf(page.url()));
}

/** The fields of that view. */
const fields = async (page: Page): Promise<StoredView['fields']> => (await storedView(page)).fields;
/** Waits until the stored view has this title. */
const isTitled = (page: Page, title: string): Promise<void> =>
  expect.poll(async () => (await storedView(page)).title).toBe(title);
/** Waits until the stored view is grouped by this property. */
const isGroupedBy = (page: Page, propertyId: string | undefined): Promise<void> =>
  expect.poll(async () => (await fields(page)).groupBy).toBe(propertyId);

/** The properties of the board the address names, by name. */
async function properties(
  page: Page,
): Promise<Record<string, { id: string; type: string; options: Record<string, string> }>> {
  return (await dev(page)).evaluate(async ({ backend }, boardId) => {
    const board = await backend.container(boardId);
    return Object.fromEntries(
      board.cardProperties.map(({ id, name, type, options }) => [
        name,
        {
          id,
          type,
          options: Object.fromEntries(options.map((option) => [option.label, option.id])),
        },
      ]),
    );
  }, placeOf(page.url()).boardId);
}

/** Changes the view the address names as the backend, without the screen: for setting a scene. */
async function patchView(page: Page, updatedFields: object): Promise<void> {
  const handle = await dev(page);
  await handle.evaluate(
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
async function undo(page: Page): Promise<void> {
  const handle = await dev(page);
  await handle.evaluate(async ({ backend, workspace }) => {
    await new Promise((resolve) => setTimeout(resolve, backend.latency + 20));
    await workspace.undoLast();
  });
}

/** Shows another view of the board, through the list behind the button of the views. */
async function showView(page: Page, name: string): Promise<void> {
  await tool(page, 'views').click();
  await page.getByRole('menuitem', { name, exact: true }).click();
  await expect(tool(page, 'views')).toHaveText(name);
}

/** The views of the first board of the seed, by title: nobody has moved one. */
const SEED_VIEWS = ['Gantt', 'Milestones', 'Month calendar', 'Status board', 'Task table'];

/** Those views in another order, each by its place in the first. */
const reordered = (...places: number[]): string[] => places.map((at) => SEED_VIEWS[at] ?? '');

/** The views in the open list: links to them. */
const listed = (page: Page): Locator =>
  page.getByRole('menu', { name: 'Views' }).locator('a[role="menuitem"]');

/**
 * Waits until the backend keeps the views of the board the address names in this order, by
 * their places: every one has a place once one of them was moved.
 */
async function isStored(page: Page, order: string[]): Promise<void> {
  const { boardId } = placeOf(page.url());
  const stored = async (): Promise<(string | undefined)[]> =>
    (await dev(page)).evaluate(async ({ backend }, board) => {
      const views = await backend.views(board);
      if (views.some((view) => view.fields.order === undefined)) return [undefined];
      const by = (view: StoredView): string => `${view.fields.order} ${view.id}`;
      return views.sort((one, other) => (by(one) < by(other) ? -1 : 1)).map((view) => view.title);
    }, boardId);
  await expect.poll(stored).toEqual(order);
}

/** Presses Tab until the element has the focus, a few times at most. */
async function tabTo(page: Page, target: Locator): Promise<void> {
  for (let press = 0; press < 16; press += 1) {
    if (await target.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press('Tab');
  }
  await expect(target).toBeFocused();
}

/** Opens a tool: by its own button where the row has one, through "…" otherwise. */
async function openTool(
  page: Page,
  name: 'properties' | 'group' | 'filter' | 'sort',
): Promise<void> {
  if (name === 'filter' || (await layout(page)) === 'row') {
    await tool(page, name).click();
  } else {
    await tool(page, 'more').click();
    await page.locator(`[role="menuitem"][data-action="${name}"]`).click();
  }
}

/** A line of the list of views that changes the view shown. */
async function viewCommand(page: Page, name: 'rename' | 'duplicate' | 'delete'): Promise<void> {
  await tool(page, 'views').click();
  await page.locator(`[role="menuitem"][data-action="${name}"]`).click();
}

/** Closes what is open on top: a popover, a menu or a sheet. */
async function closeTop(page: Page): Promise<void> {
  await page.keyboard.press('Escape');
}

const sheet = (page: Page): Locator => page.getByTestId('bottom-sheet');
const filterEditor = (page: Page): Locator => page.getByTestId('filter-editor');
const sortEditor = (page: Page): Locator => page.getByTestId('sort-editor');
const filterRows = (page: Page): Locator => filterEditor(page).locator('[data-filter-row]');

/** Chooses another property or another condition in a line of the filter. */
async function change(row: Locator, part: 'property' | 'condition', name: string): Promise<void> {
  await row.locator(`[data-slot="filter-${part}"]`).click();
  await row.page().getByRole('menuitem', { name, exact: true }).click();
}

/** Ticks an option of the value of a condition, in a list that stays open. */
async function tick(page: Page, name: string): Promise<void> {
  await page.getByRole('option', { name }).click();
}

/** Adds a condition to the open filter editor and puts it on a property. */
async function addCondition(page: Page, property: string, condition?: string): Promise<Locator> {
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
const titleValue = (row: Locator): Locator => row.getByRole('textbox', { name: 'Value for Title' });

async function addSort(page: Page, property: string): Promise<void> {
  await sortEditor(page).locator('[data-tool="add-sort"]').click();
  await page.getByRole('menuitem', { name: property, exact: true }).click();
  await expect(sortEditor(page).locator('[data-sort]').filter({ hasText: property })).toBeVisible();
}

/** The titles of the cards the view shows, top to bottom. */
async function titles(page: Page): Promise<string[]> {
  return (await cards(page).allTextContents()).map((text) => text.trim());
}

/** Waits until the cards stand in this order: each by its title, in whatever else its line shows. */
const stand = (page: Page, order: string[]): Promise<void> =>
  expect
    .poll(() => titles(page))
    .toEqual(order.map((title): unknown => expect.stringContaining(title)));

const ALL = [
  'Agree on the scope',
  'Design the screens',
  'Build',
  'Write the help pages',
  'Test',
  'Launch',
];

test.describe('the two rows', () => {
  test('a pane of 704 pixels has the whole header in one row, and nothing spills', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'needs a window that can be this wide');
    await open(page);
    await showView(page, 'Status board');
    // 1280 wide, the sidebar beside it: the pane is 1024.
    await hasLayout(page, 'row');

    // The name of the view on its button, whole.
    await setPaneWidth(page, 992);
    await expect(tool(page, 'views')).toHaveText('Status board');
    await areWhole(tool(page, 'views').locator('span'));

    await setPaneWidth(page, 704);
    await hasLayout(page, 'row');
    for (const name of ['views', 'properties', 'group', 'filter', 'sort', 'search']) {
      await expect(tool(page, name)).toBeVisible();
    }
    // No tabs; every tool has its own button in the row: "…" holds the files, R&R, the
    // board's icon (the seed gave it one) and a cover.
    await expect(header(page).getByRole('link')).toHaveCount(0);
    await tool(page, 'more').click();
    await expect(page.getByRole('menuitem')).toHaveText([
      'Import spreadsheet…',
      'R&R Studio',
      'Export to CSV',
      'Export to a calendar (.ics)',
      'Random icon',
      'Remove icon',
      'Add cover',
    ]);
    await page.keyboard.press('Escape');
    await expect(tool(page, 'views')).toHaveText('Status board');
    await areWhole(tool(page, 'views').locator('span'));
    // "New" is in the row, and the row is as wide as its content.
    await expect(header(page).getByRole('button', { name: 'New', exact: true })).toBeVisible();
    await spillsNothing(page);
    expect((await header(page).boundingBox())?.height).toBe(48);

    // One pixel less and it folds.
    await setPaneWidth(page, 703);
    await hasLayout(page, 'folded');
  });

  test('views of long names are each whole in the list, and the one shown is named on the button', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'needs a window that can be this wide');
    await open(page);
    await setPaneWidth(page, 992);
    // Long names for all five views of the board.
    const { boardId, viewId } = placeOf(page.url());
    const handle = await dev(page);
    const given = await handle.evaluate(async ({ backend }, id) => {
      const titles: Record<string, string> = {};
      for (const [at, view] of (await backend.views(id)).entries()) {
        titles[view.id] = `A longer view name ${String(at + 1)}`;
        await backend.patchView(id, view.id, { title: titles[view.id] });
      }
      return titles;
    }, boardId);
    const names = [1, 2, 3, 4, 5].map((at) => `A longer view name ${String(at)}`);
    await expect(tool(page, 'views')).toHaveText(given[viewId] ?? '');
    await tool(page, 'views').click();
    await expect(listed(page)).toHaveText(names);
    // No line is cut, and nothing spills.
    await areWhole(listed(page).locator('span'));
    await spillsNothing(page);

    // The last view, from the list: the button names it, and the list marks it.
    await listed(page).last().click();
    await expect(tool(page, 'views')).toHaveText('A longer view name 5');
    await tool(page, 'views').click();
    await expect(listed(page).last()).toHaveAttribute('aria-current', 'page');
    await expect(listed(page).first()).not.toHaveAttribute('aria-current');
  });

  test('a narrower pane folds the header, and "New" becomes a round button at the bottom', async ({
    page,
  }, testInfo) => {
    await open(page);
    await showView(page, 'Status board');
    // A pane of 644: a window of 900 with the sidebar beside the board, or a device as
    // wide as an upright tablet (WebKit's "middle" is 834) made that much narrower.
    if (testInfo.project.name === 'desktop') await resize(page, 900, 720);
    else if ((await layout(page)) === 'row') await setPaneWidth(page, 644);
    await hasLayout(page, 'folded');

    await expect(tool(page, 'views')).toContainText('Status board');
    for (const name of ['search', 'filter', 'more']) await expect(tool(page, name)).toBeVisible();
    for (const name of ['properties', 'group', 'sort']) await expect(tool(page, name)).toBeHidden();
    await expect(header(page).getByRole('link')).toHaveCount(0);

    const add = page.getByTestId('new-card');
    await expect(add).toBeVisible();
    await expect(add).toHaveAccessibleName('New');
    const place = await add.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const board = element.closest('[data-testid="board-page"]')?.getBoundingClientRect();
      return {
        width: box.width,
        height: box.height,
        round: getComputedStyle(element).borderRadius,
        fromRight: (board?.right ?? 0) - box.right,
        fromBottom: (board?.bottom ?? 0) - box.bottom,
        inHeader: element.closest('[data-testid="view-header"]') !== null,
      };
    });
    expect(place).toMatchObject({ width: 56, height: 56, fromRight: 16, fromBottom: 16 });
    expect(place.inHeader).toBe(false);
    expect(parseFloat(place.round)).toBeGreaterThanOrEqual(28);

    // It makes a card and opens it, like "New" in the row.
    await add.click();
    await expect(page.getByTestId('card-dialog')).toBeVisible();
  });

  test('a pane that gets wider unfolds the header, and folds it again when it narrows', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'needs a window that can be this wide');
    await open(page);
    await resize(page, 900, 720);
    await hasLayout(page, 'folded');
    // The sidebar cannot be folded away yet; a wider window gives the pane the same room.
    await resize(page, 1300, 720);
    await hasLayout(page, 'row');
    await expect(page.getByTestId('new-card')).toHaveText(/New/);
    await resize(page, 900, 720);
    await hasLayout(page, 'folded');
  });
});

test.describe('in Korean', () => {
  test.use({ locale: 'ko-KR' });

  test('the whole row has its names in Korean, and does not spill at 704 pixels', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'needs a window that can be this wide');
    await open(page);
    await showView(page, 'Status board');
    await setPaneWidth(page, 704);
    await hasLayout(page, 'row');
    // Icons, each named for a screen reader and by its tooltip.
    // With the number of properties the cards show (excluding relation properties).
    const shown = new Set((await fields(page)).shownProperties);
    const count = Object.values(await properties(page)).filter(
      (property) => property.type !== 'relation' && shown.has(property.id),
    ).length;
    expect(count).toBeGreaterThan(0);
    const named = `속성 (${String(count)})`;
    await expect(tool(page, 'properties')).toHaveAccessibleName(named);
    await expect(tool(page, 'properties')).not.toHaveAttribute('title');
    await tool(page, 'properties').hover();
    const tooltip = page.locator('[data-slot="tooltip-content"][data-side="bottom"]');
    await expect(tooltip).toContainText(named);
    await expect(tool(page, 'group')).toHaveAccessibleName(/그룹화 기준: Status/);
    await expect(tool(page, 'filter')).toHaveAccessibleName('필터');
    await expect(tool(page, 'sort')).toHaveAccessibleName('정렬');
    await tool(page, 'search').click();
    await expect(header(page).getByRole('searchbox', { name: '카드 검색' })).toBeFocused();
    await expect(page.getByTestId('new-card')).toHaveText(/새로 만들기/);
    await spillsNothing(page);

    // The words of the editors are Korean too.
    await tool(page, 'filter').click();
    await expect(filterEditor(page)).toContainText('조건이 없습니다');
    await filterEditor(page).locator('[data-tool="add-filter"]').click();
    const condition = filterRows(page).first().locator('[data-slot="filter-condition"]');
    await expect(condition).toContainText('포함함');
  });
});

test.describe('views', () => {
  test('choosing a view shows it and changes the address', async ({ page }) => {
    await open(page);
    // An address without a view shows the first, and leaves the focus where it was.
    await expect(page.locator('body')).toBeFocused();
    await expect(tool(page, 'views')).not.toBeFocused();
    const first = page.url();
    await showView(page, 'Task table');
    await expect(page).not.toHaveURL(first);
    const overview = page.url();
    expect((await storedView(page)).title).toBe('Task table');

    // The address is the view: loaded on its own it shows the same one.
    await open(page, overview);
    expect((await storedView(page)).title).toBe('Task table');
    await expect(tool(page, 'views')).toHaveText('Task table');
    await tool(page, 'views').click();
    const line = listed(page).filter({ hasText: 'Task table' });
    await expect(line).toHaveAttribute('aria-current', 'page');
    // A line of the list is a link to its view.
    const href = await listed(page).filter({ hasText: 'Gantt' }).getAttribute('href');
    expect(new URL(href ?? '', page.url()).href).toBe(first);
    await closeTop(page);

    await page.goBack();
    await expect(page).toHaveURL(first);
  });

  test('a view is added, renamed, copied and deleted', async ({ page }) => {
    await open(page);
    const start = page.url();
    const everyProperty = Object.values(await properties(page)).map((property) => property.id);

    // Added: a table that shows every property.
    await tool(page, 'views').click();
    await page.getByRole('menuitem', { name: 'Add table view' }).click();
    await expect(page).not.toHaveURL(start);
    await isTitled(page, 'Table view');
    const added = await fields(page);
    expect(added.viewType).toBe('table');
    expect(added.shownProperties).toEqual(everyProperty);
    // No width is stored for the title column: the table gives it one by its room.
    expect(added.columnWidths).toEqual({});

    // Renamed.
    await viewCommand(page, 'rename');
    const name = page.getByRole('textbox', { name: 'View name' });
    await expect(name).toHaveValue('Table view');
    await name.fill('Mine');
    await name.press('Enter');
    await expect(name).toBeHidden();
    await isTitled(page, 'Mine');
    await expect(header(page)).toContainText('Mine');

    // Escape leaves the name as it was.
    await viewCommand(page, 'rename');
    await name.fill('Not this');
    await name.press('Escape');
    await expect(name).toBeHidden();
    expect((await storedView(page)).title).toBe('Mine');

    // Copied: the copy is shown.
    const original = page.url();
    await viewCommand(page, 'duplicate');
    await expect(page).not.toHaveURL(original);
    await isTitled(page, 'Mine copy');
    expect((await fields(page)).shownProperties).toEqual(everyProperty);

    // Deleted, after asking: another view of the board is shown.
    const copy = page.url();
    await viewCommand(page, 'delete');
    const confirm = page.getByTestId('confirm-dialog');
    await expect(confirm).toContainText('Delete “Mine copy”?');
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirm).toBeHidden();
    expect(page.url()).toBe(copy);

    await viewCommand(page, 'delete');
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect(page).not.toHaveURL(copy);
    await expect(header(page)).not.toContainText('Mine copy');
    await expect(header(page)).toBeVisible();

    // Undo brings the view back.
    await undo(page);
    await showView(page, 'Mine copy');
    expect(page.url()).toBe(copy);
  });

  test('a line of the list opens its view in a new tab, by a held key, the middle button or the keys', async ({
    page,
    context,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'a mouse and its keys');
    await open(page);
    const first = page.url();
    const views = tool(page, 'views');
    await views.click();
    const line = listed(page).filter({ hasText: 'Task table' });
    const href = new URL((await line.getAttribute('href')) ?? '', page.url()).href;
    /** Takes the step that opens a new tab: the line's view is there, and this tab shows what it showed. */
    const newTab = async (step: () => Promise<void>): Promise<void> => {
      const [tab] = await Promise.all([context.waitForEvent('page'), step()]);
      await expect(tab).toHaveURL(href);
      await expect(tool(tab, 'views')).toHaveText('Task table');
      expect(page.url()).toBe(first);
      await expect(views).toHaveText('Gantt');
      await tab.close();
    };

    await newTab(() => line.click({ modifiers: ['ControlOrMeta'] }));
    await views.click();
    await newTab(() => line.click({ button: 'middle' }));

    // From the keys: Enter with Ctrl (⌘ on a Mac) on the line, as on a link.
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu', { name: 'Views' })).toHaveCount(0);
    await views.focus();
    await page.keyboard.press('Enter');
    await expect(listed(page).first()).toBeFocused();
    for (const _ of [1, 2, 3, 4]) await page.keyboard.press('ArrowDown');
    await expect(line).toBeFocused();
    await newTab(() => page.keyboard.press('ControlOrMeta+Enter'));
  });

  test('a view is renamed, copied and deleted by the keys alone', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'a keyboard');
    await open(page);
    const views = tool(page, 'views');
    await views.focus();
    /** Opens the list from the button and goes to the line whose name starts with `letters`. */
    const choose = async (keys: string[], name: string): Promise<void> => {
      await expect(views).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(listed(page).first()).toBeFocused();
      for (const key of keys) await page.keyboard.press(key);
      await expect(page.getByRole('menuitem', { name })).toBeFocused();
      await page.keyboard.press('Enter');
    };

    // By its letters. (The list keeps letters typed for a second, also into its next
    // opening: the lines after this are reached by End and the arrows.)
    await choose(['r', 'e', 'n'], 'Rename view');
    const name = page.getByRole('textbox', { name: 'View name' });
    await expect(name).toBeFocused();
    await page.keyboard.press('ControlOrMeta+A');
    await page.keyboard.type('Typed');
    await page.keyboard.press('Enter');
    await expect(name).toBeHidden();
    await isTitled(page, 'Typed');
    await expect(views).toHaveText('Typed');

    const renamed = page.url();
    await choose(['End', 'ArrowUp'], 'Duplicate view');
    await expect(page).not.toHaveURL(renamed);
    await expect(views).toHaveText('Typed copy');
    await expect(page.getByTestId('view-shown')).toHaveText('Now showing: Typed copy');

    const copy = page.url();
    // Asked, and let be: the focus is back on the button.
    await choose(['End'], 'Delete view');
    await expect(page.getByRole('alertdialog')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('alertdialog')).toHaveCount(0);
    await expect(views).toBeFocused();
    expect(page.url()).toBe(copy);

    await choose(['End'], 'Delete view');
    // The question has the keys, then Cancel, then Delete.
    const confirm = page.getByTestId('confirm-dialog');
    await expect(page.getByRole('alertdialog')).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(confirm.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(confirm.getByRole('button', { name: 'Delete' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page).not.toHaveURL(copy);
    await expect(views).not.toHaveText('Typed copy');
    await expect(views).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(listed(page).filter({ hasText: 'Typed copy' })).toHaveCount(0);
  });

  test('a view is moved down and up the list by the keys alone, the list staying open', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'a keyboard');
    await open(page);
    const views = tool(page, 'views');
    await views.focus();
    await page.keyboard.press('Enter');
    await expect(listed(page)).toHaveText(SEED_VIEWS);
    const line = (name: string): Locator => listed(page).filter({ hasText: name });
    await expect(line('Gantt')).toBeFocused();
    // Alt and an arrow on the line, which keeps the focus where it goes.
    await page.keyboard.press('Alt+ArrowDown');
    const second = reordered(1, 0, 2, 3, 4);
    await expect(listed(page)).toHaveText(second);
    await expect(line('Gantt')).toBeFocused();
    await expect(page.getByText('Gantt is now 2 of 5')).toBeAttached();
    await page.keyboard.press('Alt+ArrowDown');
    await expect(listed(page)).toHaveText(reordered(1, 2, 0, 3, 4));
    await expect(page.getByText('Gantt is now 3 of 5')).toBeAttached();
    await page.keyboard.press('Alt+ArrowUp');
    await expect(listed(page)).toHaveText(second);
    await expect(line('Gantt')).toBeFocused();
    await isStored(page, second);
    // The arrows alone go from line to line, past the buttons at their ends.
    await page.keyboard.press('ArrowDown');
    await expect(line('Month calendar')).toBeFocused();
    await page.keyboard.press('ArrowUp');
    await page.keyboard.press('ArrowUp');
    await expect(line('Milestones')).toBeFocused();
    // At the top, Alt and up goes nowhere.
    await page.keyboard.press('Alt+ArrowUp');
    await expect(listed(page)).toHaveText(second);

    // Closed, the list keeps the order and says nothing of the moves when it opens again.
    await closeTop(page);
    await expect(views).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(listed(page)).toHaveText(second);
    await expect(page.getByText('Gantt is now 2 of 5')).toHaveCount(0);
    // And the view shown is still the one it was.
    await closeTop(page);
    await expect(views).toHaveText('Gantt');
  });

  test('a view is moved by the buttons at the end of its line, the list staying open', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'a mouse');
    await open(page);
    await tool(page, 'views').click();
    const menu = page.getByRole('menu', { name: 'Views' });
    const down = menu.locator('[data-line-tool][data-action="move-down"]').first();
    await expect(down).toHaveAttribute('title', 'Move Gantt down (Alt+↓)');
    await down.click();
    await expect(listed(page)).toHaveText(reordered(1, 0, 2, 3, 4));
    await expect(listed(page).filter({ hasText: 'Gantt' })).toBeFocused();
    // A name of the list is whole beside its buttons.
    await areWhole(listed(page).locator('span'));
  });

  test('on a compact page the sheet of views moves one by the keys alone', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'a keyboard');
    await open(page);
    await resize(page, 390, 844);
    await hasLayout(page, 'folded');
    const views = tool(page, 'views');
    const shown = (await views.textContent())?.trim() ?? '';
    await views.focus();
    await page.keyboard.press('Enter');
    await expect(sheet(page)).toBeVisible();
    // It names the view the lines after the views change, and the board.
    await expect(sheet(page).getByText(`Project schedule · showing ${shown}`)).toBeVisible();
    const lines = sheet(page).locator('a[role="menuitem"]');
    await expect(lines).toHaveText(SEED_VIEWS);
    // Tab reaches the buttons of the sheet, which keep the focus.
    const down = sheet(page).getByRole('menuitem', { name: 'Move Month calendar down' });
    // Its tooltip, for a mouse in a narrow window, says the keys too: not its name again.
    await expect(down).toHaveAttribute('title', 'Move Month calendar down (Alt+↓)');
    await tabTo(page, down);
    await page.keyboard.press('Enter');
    await expect(lines).toHaveText(reordered(0, 1, 3, 2, 4));
    await expect(down).toBeFocused();
    await expect(sheet(page).getByText('Month calendar is now 4 of 5')).toBeAttached();
    await page.keyboard.press('Enter');
    await expect(lines.last()).toHaveText('Month calendar');
    // At the end, down is no way: the focus goes to up, which is.
    await expect(down).toBeDisabled();
    const up = sheet(page).getByRole('menuitem', { name: 'Move Month calendar up' });
    await expect(up).toBeFocused();
    // Pressed twice before the first is answered: the word of the first, coming
    // after the second is shown, does not put the list back, nor take the focus.
    await page.keyboard.press('Enter');
    await page.keyboard.press('Enter');
    await expect(lines).toHaveText(SEED_VIEWS);
    await expect(sheet(page).getByText('Month calendar is now 3 of 5')).toBeAttached();
    await expect(up).toBeFocused();
    await isStored(page, SEED_VIEWS);
    await expect(up).toBeFocused();
    // And Alt and an arrow on a line, as in the dropdown.
    const first = lines.filter({ hasText: 'Gantt' });
    await first.focus();
    await page.keyboard.press('Alt+ArrowDown');
    await expect(lines.nth(1)).toHaveText('Gantt');
    await expect(first).toBeFocused();
    await isStored(page, reordered(1, 0, 2, 3, 4));
  });

  test('the last view of a board cannot be deleted', async ({ page }) => {
    await open(page);
    await open(page, await boardAddress(page, 'Meeting notes'));
    const handle = await dev(page);
    await handle.evaluate(async ({ backend }, { boardId, viewId }) => {
      for (const view of await backend.views(boardId)) {
        if (view.id !== viewId) await backend.deleteView(boardId, view.id);
      }
    }, placeOf(page.url()));
    await tool(page, 'views').click();
    await expect(page.locator('[role="menuitem"][data-action="delete"]')).toBeDisabled();
    await expect(page.locator('[role="menuitem"][data-action="duplicate"]')).toBeEnabled();
  });
});

test.describe('what a view shows', () => {
  test('properties are switched on and off, each as it is pressed', async ({ page }) => {
    await open(page);
    await showView(page, 'Status board');
    const all = await properties(page);
    const phase = all.Phase?.id ?? '';
    expect((await fields(page)).shownProperties).not.toContain(phase);

    await openTool(page, 'properties');
    const panel = page.getByTestId('properties-panel');
    const toggle = panel.getByRole('switch', { name: 'Phase' });
    const owner = panel.getByRole('switch', { name: 'Owner' });
    const are = async (phaseOn: boolean, ownerOn: boolean): Promise<void> => {
      await expect(toggle).toHaveAttribute('aria-checked', String(phaseOn));
      await expect(owner).toHaveAttribute('aria-checked', String(ownerOn));
    };
    await are(false, true);
    // The list has the non-relation properties of the board and nothing else: a card always shows
    // its title and the marks of a description and of a checklist, so neither has a switch.
    await expect(panel.getByRole('switch', { name: 'Comments and description' })).toHaveCount(0);
    await expect(panel.getByRole('switch', { name: 'Title' })).toHaveCount(0);
    expect(await panel.getByRole('switch').count()).toBe(
      Object.values(all).filter((property) => property.type !== 'relation').length,
    );

    await toggle.click();
    await are(true, true);
    await expect.poll(async () => (await fields(page)).shownProperties).toContain(phase);
    // The list stays open for the next one.
    await owner.click();
    await are(true, false);

    // Each switch was one change: one undo brings Owner back, the next takes Phase out.
    await undo(page);
    await are(true, true);
    await undo(page);
    await are(false, true);
    expect((await fields(page)).shownProperties).not.toContain(phase);
  });

  test('grouping by another property starts its columns over, and one undo takes it back', async ({
    page,
  }) => {
    await open(page);
    await showView(page, 'Status board');
    const all = await properties(page);
    const before = await fields(page);
    expect(before.groupBy).toBe(all.Status?.id);
    // Hide a column, so that there is something for the change to clear.
    const firstStatus = Object.values(all.Status?.options ?? {})[0] ?? '';
    const visibleGroups = before.visibleGroups.filter((id) => id !== firstStatus);
    await patchView(page, { visibleGroups, hiddenGroups: [firstStatus] });

    await openTool(page, 'group');
    const choices = page.getByRole('menuitem');
    // A board is always grouped: there is no "none" to pick.
    await expect(choices.filter({ hasText: 'Ungroup' })).toHaveCount(0);
    await expect(choices.filter({ hasText: 'Estimated hours' })).toHaveCount(0);
    await choices.filter({ hasText: 'Phase' }).click();
    // Picking one closes the list.
    await expect(choices).toHaveCount(0);

    await isGroupedBy(page, all.Phase?.id);
    const after = await fields(page);
    expect(after.visibleGroups).toEqual(['', ...Object.values(all.Phase?.options ?? {})]);
    expect(after.hiddenGroups).toEqual([]);
    if ((await layout(page)) === 'row') {
      await expect(tool(page, 'group')).toHaveAccessibleName(/Group by: Phase/);
    }

    await undo(page);
    await isGroupedBy(page, all.Status?.id);
    expect(await fields(page)).toMatchObject({ visibleGroups, hiddenGroups: [firstStatus] });
  });

  test('a table can be grouped by nothing', async ({ page }) => {
    await open(page);
    await showView(page, 'Task table');
    expect((await fields(page)).groupBy ?? '').toBe('');
    for (const [name, propertyId] of [
      ['Status', (await properties(page)).Status?.id],
      ['Ungroup', ''],
    ] as const) {
      await openTool(page, 'group');
      await page.getByRole('menuitem', { name, exact: true }).click();
      await isGroupedBy(page, propertyId);
    }
    expect((await fields(page)).visibleGroups).toEqual([]);
  });
});

test.describe('filter', () => {
  test.beforeEach(async ({ page }) => {
    await open(page);
    await showView(page, 'Task table');
    await expect(cards(page)).toHaveCount(6);
  });

  test('options, text, a date and emptiness each change how many cards there are', async ({
    page,
  }) => {
    await openTool(page, 'filter');
    await expect(filterEditor(page)).toContainText('No conditions');

    // Options: ticked in a list that stays open.
    const phase = await addCondition(page, 'Phase');
    await expect(phase.locator('[data-slot="filter-condition"]')).toContainText('includes');
    await expect(cards(page)).toHaveCount(6);
    await phase.locator('[data-slot="property-select"]').click();
    await tick(page, 'Planning');
    await expect(cards(page)).toHaveCount(2);
    await tick(page, 'Launch');
    await expect(cards(page)).toHaveCount(3);
    await closeTop(page);
    await expect(filterEditor(page)).toBeVisible();
    await expect(tool(page, 'filter').locator('[data-count]')).toHaveText('1');

    // The same options, the other way round.
    await change(phase, 'condition', "doesn't include");
    await expect(cards(page)).toHaveCount(3);

    // Emptiness has nothing to compare with.
    await change(phase, 'condition', 'is empty');
    await expect(cards(page)).toHaveCount(0);
    await expect(phase.locator('[data-slot="property-select"]')).toHaveCount(0);
    await change(phase, 'condition', 'is not empty');
    await expect(cards(page)).toHaveCount(6);

    // Another property: the condition becomes one its kind of value has.
    await change(phase, 'property', 'Title');
    const title = filterRows(page).first();
    await expect(title.locator('[data-slot="filter-condition"]')).toContainText('is');
    await change(title, 'condition', 'contains');
    await titleValue(title).fill('THE SC');
    await titleValue(title).press('Enter');
    await expect(cards(page)).toHaveCount(2);
    // In whatever order: a line starts with the icon of its card.
    const both = ['Agree on the scope', 'Design the screens'];
    expect(await titles(page)).toEqual(
      expect.arrayContaining(both.map((each): unknown => expect.stringContaining(each))),
    );

    // A date: a day picked from the calendar, on a board with both an updated-time and a date property.
    await closeTop(page);
    await open(page, await boardAddress(page, 'Customer contacts'));
    await showView(page, 'All customers');
    await expect(cards(page)).toHaveCount(5);
    await openTool(page, 'filter');
    const changed = await addCondition(page, 'Last changed at', 'is after');
    const date = changed.locator('[data-slot="filter-date"]');
    await date.click();
    const picker = page.locator('[data-slot="filter-date-picker"]');
    await picker.getByRole('button', { name: 'Today', exact: true }).click();
    await expect(date).not.toContainText('Empty');
    await expect(cards(page)).toHaveCount(0);
    await change(changed, 'condition', 'is before');
    await expect(cards(page)).toHaveCount(5);
    const stored = (await fields(page)).filter.filters[0] as { values: string[] };
    expect(stored.values[0]).toMatch(/^\d{4}-\d{2}-\d{2}$/);

    // Three of the five cards have a next contact date.
    await change(changed, 'property', 'Next contact');
    await change(changed, 'condition', 'is set');
    await expect(cards(page)).toHaveCount(3);
    await expect(date).toHaveCount(0);
  });

  test('several conditions: all of them, or any one; and undo, a step at a time', async ({
    page,
  }) => {
    await openTool(page, 'filter');
    const phase = await addCondition(page, 'Phase');
    await phase.locator('[data-slot="property-select"]').click();
    await tick(page, 'Building');
    await closeTop(page);
    await expect(cards(page)).toHaveCount(3);
    // With one condition there is nothing to choose between.
    const match = filterEditor(page).getByRole('radiogroup');
    await expect(match).toHaveCount(0);

    const title = await addCondition(page, 'Title', 'contains');
    await titleValue(title).fill('the');
    await titleValue(title).press('Enter');
    await expect(cards(page)).toHaveCount(1);
    await expect(cards(page)).toContainText('Write the help pages');
    await expect(tool(page, 'filter').locator('[data-count]')).toHaveText('2');

    await expect(match.getByRole('radio', { name: 'All conditions' })).toBeChecked();
    await match.getByRole('radio', { name: 'Any condition' }).click();
    await expect(cards(page)).toHaveCount(5);
    expect((await fields(page)).filter.operation).toBe('or');

    // Undo: back to "all", then the text goes, then the condition on the title.
    await undo(page);
    await expect(cards(page)).toHaveCount(1);
    await expect(match.getByRole('radio', { name: 'All conditions' })).toBeChecked();
    await undo(page);
    await expect(cards(page)).toHaveCount(3);
    await expect(titleValue(title)).toHaveValue('');

    // A person: the members of the board, ticked like options.
    await change(title, 'property', 'Owner');
    await title.locator('[data-slot="property-person"]').click();
    const people = page.getByRole('option');
    await expect(people.first()).toBeVisible();
    expect(await people.count()).toBeGreaterThanOrEqual(3);
    await people.first().click();
    await closeTop(page);
    const owner = (await fields(page)).filter.filters[1] as { values: string[] };
    expect(owner.values).toHaveLength(1);
  });

  test('a group deeper than the editor goes is said to be there, and survives every edit', async ({
    page,
  }) => {
    const all = await properties(page);
    const holds = (text: string): object => ({
      propertyId: 'title',
      condition: 'contains',
      values: [text],
    });
    // A group in the filter, and in it the group the editor does not open.
    const nested = { operation: 'or', filters: [holds('scope'), holds('help')] };
    const wrapper = { operation: 'and', filters: [nested] };
    await patchView(page, { filter: { operation: 'and', filters: [wrapper] } });
    await expect(cards(page)).toHaveCount(2);
    await expect(tool(page, 'filter').locator('[data-count]')).toHaveText('2');

    await openTool(page, 'filter');
    await expect(filterEditor(page).locator('[data-filter-group]')).toHaveCount(1);
    await expect(page.getByTestId('filter-nested')).toContainText('Nested groups of conditions: 1');
    await expect(filterRows(page)).toHaveCount(0);

    // Add a condition, change it, change how they combine, remove it: the group is as it was.
    const phase = await addCondition(page, 'Phase');
    await phase.locator('[data-slot="property-select"]').click();
    await tick(page, 'Building');
    await closeTop(page);
    await expect(cards(page)).toHaveCount(1);
    const { id: propertyId, options } = all.Phase ?? {};
    const building = { propertyId, condition: 'includes', values: [options?.Building] };
    const stored = (await fields(page)).filter;
    expect(stored).toEqual({ operation: 'and', filters: [wrapper, building] });
    await filterEditor(page)
      .getByRole('radiogroup', { name: 'Which conditions a card has to meet' })
      .getByRole('radio', { name: 'Any condition' })
      .click();
    await expect(cards(page)).toHaveCount(4);
    await phase.locator('[data-remove]').click();
    await expect(filterRows(page)).toHaveCount(0);
    expect((await fields(page)).filter).toEqual({ operation: 'or', filters: [wrapper] });
    await expect(cards(page)).toHaveCount(2);
  });
});

test.describe('sort', () => {
  test('several sorts apply in their order, each in its direction', async ({ page }) => {
    await open(page);
    await showView(page, 'Task table');
    await patchView(page, { sort: [] });
    await expect.poll(async () => (await fields(page)).sort).toEqual([]);
    await expect(cards(page)).toHaveCount(6);
    const phaseId = (await properties(page)).Phase?.id ?? '';
    const ascending = [...ALL].sort();
    const descending = [...ascending].reverse();

    await openTool(page, 'sort');
    await expect(sortEditor(page)).toContainText('No sort');
    await expect(page.getByTestId('sort-notice')).toHaveCount(0);

    await addSort(page, 'Title');
    await stand(page, ascending);
    // A table is one of the views whose cards are dragged: the editor says what the sort turns off.
    await expect(page.getByTestId('sort-notice')).toContainText('cannot be dragged');
    await expect(tool(page, 'sort').locator('[data-count]')).toHaveText('1');

    // Reversed.
    const byTitle = sortEditor(page).locator('[data-sort="__title"]');
    await byTitle.getByRole('button', { name: /Title: Ascending/ }).click();
    await expect(byTitle.getByRole('button', { name: /Title: Descending/ })).toBeVisible();
    await stand(page, descending);

    // A second sort only orders what the first leaves equal: here nothing.
    await addSort(page, 'Phase');
    await stand(page, descending);
    expect((await fields(page)).sort).toEqual([
      { propertyId: '__title', reversed: true },
      { propertyId: phaseId, reversed: false },
    ]);

    // Moved up, the phase decides first and the title, still reversed, within it.
    const byPhase = sortEditor(page).locator(`[data-sort="${phaseId}"]`);
    const up = byPhase.getByRole('button', { name: 'Move Phase up' });
    const down = byPhase.getByRole('button', { name: 'Move Phase down' });
    await expect(down).toBeDisabled();
    await up.click();
    await expect(sortEditor(page).getByRole('status')).toHaveText('Phase is now number 1 of 2.');
    await expect(up).toBeDisabled();
    // The focus went with the line, to the button that still works.
    await expect(down).toBeFocused();
    await stand(page, [
      'Write the help pages',
      'Test',
      'Build',
      'Launch',
      'Design the screens',
      'Agree on the scope',
    ]);

    // A property is sorted by once: it is no longer offered.
    const add = sortEditor(page).locator('[data-tool="add-sort"]');
    await add.click();
    await expect(page.getByRole('menuitem', { name: 'Status', exact: true })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'Phase', exact: true })).toHaveCount(0);
    await closeTop(page);

    // Removed: the title alone again. The focus is not left on a button that is gone.
    await byPhase.getByRole('button', { name: 'Remove the sort by Phase' }).click();
    await expect(byPhase).toHaveCount(0);
    await expect(add).toBeFocused();
    await stand(page, descending);

    await undo(page);
    await expect(sortEditor(page).locator('[data-sort]')).toHaveCount(2);
  });
});

test.describe('search', () => {
  test('narrows the cards as it is typed; closing it brings them back', async ({ page }) => {
    await open(page);
    await showView(page, 'Task table');
    await expect(cards(page)).toHaveCount(6);
    const folded = (await layout(page)) === 'folded';
    // By its element: while the folded row has it away, it has no role to be found by.
    const field = header(page).locator('input[type="search"]');

    // Away until its button is pressed, in either row.
    await expect(field).toBeHidden();
    await tool(page, 'search').click();
    await expect(field).toBeFocused();
    if (folded) {
      // The row is the search field now.
      await expect(header(page).getByRole('searchbox', { name: 'Search cards' })).toBeVisible();
      const covered = await header(page).evaluate((element) => {
        const search = element.querySelector('[data-testid="view-search"]');
        const onTop = (selector: string): boolean => {
          const box = element.querySelector(selector)?.getBoundingClientRect();
          if (!box) return false;
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return search?.contains(hit) ?? false;
        };
        return {
          wide: search?.getBoundingClientRect().width === element.getBoundingClientRect().width,
          views: onTop('[data-tool="views"]'),
          filter: onTop('[data-tool="filter"]') || !element.querySelector('[data-tool="filter"]'),
        };
      });
      expect(covered).toEqual({ wide: true, views: true, filter: true });
    }

    await field.pressSequentially('the sc');
    await expect(cards(page)).toHaveCount(2);
    await field.pressSequentially('o');
    await expect(cards(page)).toHaveCount(1);
    await expect(cards(page)).toContainText('Agree on the scope');
    // Search is the reader's own: nothing of it is stored in the view.
    expect(JSON.stringify(await storedView(page))).not.toContain('the sco');

    if (folded) {
      await header(page).getByRole('button', { name: 'Close search' }).click();
      await expect(field).toBeHidden();
      await expect(tool(page, 'search')).toBeFocused();
      await expect(tool(page, 'views')).toBeVisible();
    } else {
      // In the whole row the field is where its button was, and the button of the views
      // stays as it was; Escape gives the search its button back.
      await expect(tool(page, 'search')).toHaveCount(0);
      await expect(tool(page, 'views')).toHaveText('Task table');
      await field.press('Escape');
      await expect(field).toBeHidden();
      await expect(tool(page, 'search')).toBeFocused();
    }
    await expect(field).toHaveValue('');
    await expect(cards(page)).toHaveCount(6);

    // Another view starts without the search.
    await tool(page, 'search').click();
    await expect(field).toBeFocused();
    await field.fill('scope');
    await expect(cards(page)).toHaveCount(1);
    if (folded) {
      // While the field covers the row, what is under it is out of reach.
      expect(
        await tool(page, 'more').evaluate((element) => element.closest('[inert]') !== null),
      ).toBe(true);
      await page.goBack();
    } else {
      await showView(page, 'Status board');
    }
    await expect(field).toHaveValue('');
  });
});

test.describe('a compact page', () => {
  test('menus are sheets, and the back button closes them', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'mobile', 'the compact stage');
    await open(page);
    await showView(page, 'Task table');
    const address = page.url();

    // The list of views.
    await tool(page, 'views').click();
    await expect(sheet(page)).toBeVisible();
    await expect(
      sheet(page).getByRole('menuitem', { name: 'Task table', exact: true }),
    ).toBeVisible();
    // Its buttons that move a view are what a finger presses: 44 pixels at least.
    const up = sheet(page).getByRole('menuitem', { name: 'Move Task table up' });
    expect((await up.boundingBox())?.height).toBeGreaterThanOrEqual(44);
    await page.goBack();
    await expect(sheet(page)).toHaveCount(0);
    expect(page.url()).toBe(address);

    // The filter. Nothing in it has the focus: the keyboard waits to be asked for.
    await tool(page, 'filter').click();
    await expect(sheet(page)).toBeVisible();
    await expect(sheet(page)).toContainText('Filter');
    await expect(sheet(page)).toBeFocused();
    const title = await addCondition(page, 'Title', 'contains');
    // A sheet over the sheet, for the list of properties, came and went.
    await expect(sheet(page)).toHaveCount(1);
    // The line is folded in two: the value is under the property, not beside it.
    const boxes = await title.evaluate((row) => ({
      property: row.querySelector('[data-slot="filter-property"]')?.getBoundingClientRect().bottom,
      value: row.querySelector('[data-slot="filter-value"]')?.getBoundingClientRect().top,
    }));
    expect(boxes.value).toBeGreaterThanOrEqual(boxes.property ?? Infinity);
    // What a finger presses is 44 pixels high.
    for (const slot of ['filter-property', 'filter-condition']) {
      const box = await title.locator(`[data-slot="${slot}"]`).boundingBox();
      expect(box?.height).toBeGreaterThanOrEqual(44);
    }
    const text = titleValue(title);
    expect(await text.evaluate((element) => parseFloat(getComputedStyle(element).fontSize))).toBe(
      16,
    );
    await text.fill('scope');
    await text.press('Enter');
    await expect(cards(page)).toHaveCount(1);
    await page.goBack();
    await expect(sheet(page)).toHaveCount(0);
    expect(page.url()).toBe(address);
    await expect(cards(page)).toHaveCount(1);

    // "…" and, from it, the sort: one sheet takes the place of the other, and back closes it.
    await tool(page, 'more').click();
    await expect(sheet(page)).toContainText('View menu');
    await sheet(page).locator('[data-action="sort"]').click();
    await expect(sortEditor(page)).toBeVisible();
    await expect(sheet(page)).toHaveCount(1);
    await addSort(page, 'Title');
    await page.goBack();
    await expect(sheet(page)).toHaveCount(0);
    expect(page.url()).toBe(address);
    // One more step back leaves the view, as it would have without the sheets.
    await page.goBack();
    await expect(page).not.toHaveURL(address);
    await expect(header(page)).toBeVisible();

    // "Done" closes a sheet too.
    await tool(page, 'filter').click();
    await sheet(page).getByRole('button', { name: 'Done' }).click();
    await expect(sheet(page)).toHaveCount(0);
  });
});

test.describe('a board the reader may only look at', () => {
  test('has the views and search, and nothing that changes the view', async ({ page }) => {
    await open(page);
    await open(page, await boardAddress(page, 'Study notes'));
    for (const name of ['properties', 'group', 'filter', 'sort', 'rename']) {
      await expect(tool(page, name)).toHaveCount(0);
    }
    await expect(page.getByTestId('new-card')).toHaveCount(0);
    // "…" saves the view as files, which changes nothing of it, and where the
    // row is folded opens the board's insights (a button of the row elsewhere).
    const folded = (await layout(page)) !== 'row';
    await expect(tool(page, 'insights')).toHaveCount(folded ? 0 : 1);
    await tool(page, 'more').click();
    await expect(page.getByRole('menuitem')).toHaveText([
      'Export to CSV',
      'Export to a calendar (.ics)',
      ...(folded ? ['Insights'] : []),
    ]);
    await page.keyboard.press('Escape');

    await showView(page, 'By subject');
    expect((await storedView(page)).title).toBe('By subject');
    // The list switches views and offers nothing else: its lines are the five views.
    await tool(page, 'views').click();
    await expect(page.getByRole('menuitem')).toHaveCount(5);
    await expect(page.locator('a[role="menuitem"]')).toHaveCount(5);
    // Nor are they moved.
    await expect(page.locator('[data-line-tool]')).toHaveCount(0);
    await closeTop(page);
    await tool(page, 'search').click();
    const before = await cards(page).count();
    expect(before).toBeGreaterThan(1);
    await header(page).getByRole('searchbox', { name: 'Search cards' }).fill('index');
    await expect.poll(() => cards(page).count()).toBeLessThan(before);
    await expect(cards(page).first()).toContainText('Why an index is fast');
  });
});

test.describe('while the window changes size', () => {
  /** Where the open popover is from a tool: how far below it, and how far beside it (0 or less: under it). */
  const anchored = (
    page: Page,
    name: string,
  ): Promise<{ below: number; across: number } | undefined> =>
    page.evaluate((selector) => {
      const button = document.querySelector(selector)?.getBoundingClientRect();
      const popover = document
        .querySelector('[data-slot="popover-content"]')
        ?.getBoundingClientRect();
      if (!button || !popover) return undefined;
      return {
        below: popover.top - button.bottom,
        across: Math.max(button.left - popover.right, popover.left - button.right),
      };
    }, `[data-tool="${name}"]`);

  test('what is open stays open, and what was typed stays typed', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'starts wide and goes through every stage');
    await open(page);
    await showView(page, 'Task table');
    await tool(page, 'search').click();
    const field = header(page).getByRole('searchbox', { name: 'Search cards' });
    await field.fill('e');
    await expect(cards(page)).toHaveCount(6);
    await field.fill('the sc');
    await expect(cards(page)).toHaveCount(2);

    // The filter open in the whole row, with a text typed and not yet saved.
    await openTool(page, 'filter');
    const title = await addCondition(page, 'Title', 'contains');
    const text = titleValue(title);
    const holds = async (...values: string[]): Promise<void> => {
      const contains = { propertyId: 'title', condition: 'contains', values };
      expect((await fields(page)).filter.filters).toEqual([contains]);
    };
    await text.pressSequentially('scope');
    await holds();

    // Narrower: the row folds. The popover is the same one, and so is the field in it.
    const kept = await text.elementHandle();
    const isKept = (): Promise<boolean> => text.evaluate((element, one) => element === one, kept);
    await resize(page, 900, 720);
    await hasLayout(page, 'folded');
    await expect(filterEditor(page)).toBeVisible();
    await expect(page.locator('[data-slot="popover-content"]')).toHaveCount(1);
    await expect(text).toHaveValue('scope');
    await expect(text).toBeFocused();
    expect(await isKept()).toBe(true);
    // The search text is there too, and the folded row shows it.
    await expect(field).toHaveValue('the sc');
    await expect(field).toBeVisible();

    // Compact: the popover becomes a sheet. It is built anew; the text was saved on the way.
    await resize(page, 500, 720);
    await expect(sheet(page)).toBeVisible();
    await expect(page.locator('[data-slot="popover-content"]')).toHaveCount(0);
    await expect(filterEditor(page)).toBeVisible();
    await expect(text).toHaveValue('scope');
    // The field is another element than before, and the focus did not come along:
    // to keep those, the shared surfaces (`PickerSurface`, `ActionMenu`) would
    // have to draw their content once for the sheet and the popover, not once in
    // each.
    expect(await isKept()).toBe(false);
    await expect(text).not.toBeFocused();
    await expect(field).toHaveValue('the sc');
    await expect(cards(page)).toHaveCount(1);
    await holds('scope');

    // And back to a popover, and to the whole row.
    await resize(page, 700, 720);
    await expect(sheet(page)).toHaveCount(0);
    await expect(page.locator('[data-slot="popover-content"]')).toHaveCount(1);
    await expect(text).toHaveValue('scope');
    await resize(page, 1280, 720);
    await hasLayout(page, 'row');
    await expect(filterEditor(page)).toBeVisible();
    await expect(field).toHaveValue('the sc');
    // The popover is next to the button it belongs to.
    const below = (await anchored(page, 'filter'))?.below;
    expect(below).toBeGreaterThanOrEqual(0);
    expect(below).toBeLessThan(16);
  });

  test('a tool opened from "…" stays open, next to "…" or to its own button', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'starts wide and goes through every stage');
    await open(page);
    await showView(page, 'Status board');
    await resize(page, 900, 720);
    await hasLayout(page, 'folded');
    await openTool(page, 'sort');
    await expect(sortEditor(page)).toBeVisible();
    // Under "…", which is where it was opened from.
    await expect.poll(async () => (await anchored(page, 'more'))?.below).toBeLessThan(16);
    expect((await anchored(page, 'more'))?.across).toBeLessThanOrEqual(0);

    // The pane widens: the sort has its own button now, and the popover is under that.
    await resize(page, 1300, 720);
    await hasLayout(page, 'row');
    await expect(sortEditor(page)).toBeVisible();
    await expect(tool(page, 'sort')).toBeVisible();
    await expect.poll(async () => (await anchored(page, 'sort'))?.across).toBeLessThanOrEqual(0);
    expect((await anchored(page, 'sort'))?.below).toBeLessThan(16);

    // The name of a view being typed outlives the surface it is typed on.
    await closeTop(page);
    await resize(page, 700, 720);
    await viewCommand(page, 'rename');
    const name = page.getByRole('textbox', { name: 'View name' });
    await name.fill('Half typed');
    await resize(page, 500, 720);
    await expect(sheet(page)).toBeVisible();
    await expect(name).toHaveValue('Half typed');
    await resize(page, 700, 720);
    await expect(sheet(page)).toHaveCount(0);
    await expect(name).toHaveValue('Half typed');
    expect((await storedView(page)).title).toBe('Status board');
    await name.press('Enter');
    await isTitled(page, 'Half typed');
  });
});

/**
 * The pictures of the view header, into `target/screens/view-header/`
 * (`e2e/screens.ts`): every scene at the stage of the
 * project that runs, light and dark. Only with `FVOCI_SCREENS=1`:
 *
 *   FVOCI_SCREENS=1 pnpm exec playwright test e2e/view-header.spec.ts -g pictures
 */
test.describe('pictures', () => {
  test.skip(process.env.FVOCI_SCREENS !== '1', 'only when asked for');

  const STAGES: Record<string, string> = {
    mobile: 'compact',
    middle: 'medium',
    desktop: 'expanded',
  };
  const directory = screensDir('view-header');

  type Scene = (page: Page) => Promise<void>;
  const SCENES: Record<string, Scene> = {
    header: async () => undefined,
    views: async (page) => {
      await tool(page, 'views').click();
      await expect(page.getByRole('menuitem').first()).toBeVisible();
    },
    more: async (page) => {
      test.skip((await layout(page)) === 'row', 'the whole row of a table has nothing behind "…"');
      await tool(page, 'more').click();
      await expect(page.getByRole('menuitem').first()).toBeVisible();
    },
    properties: async (page) => {
      await openTool(page, 'properties');
      await expect(page.getByTestId('properties-panel')).toBeVisible();
    },
    group: async (page) => {
      await openTool(page, 'group');
      await expect(page.getByRole('menuitem').first()).toBeVisible();
    },
    filter: async (page) => {
      const all = await properties(page);
      await patchView(page, {
        filter: {
          operation: 'and',
          filters: [
            {
              propertyId: all.Phase?.id,
              condition: 'includes',
              values: [all.Phase?.options.Planning, all.Phase?.options.Building],
            },
            { propertyId: 'title', condition: 'contains', values: ['the'] },
            { propertyId: all.Period?.id, condition: 'isBefore', values: ['2026-12-24'] },
            { propertyId: all.Period?.id, condition: 'isSet', values: [] },
          ],
        },
      });
      await openTool(page, 'filter');
      await expect(filterRows(page)).toHaveCount(4);
    },
    sort: async (page) => {
      const all = await properties(page);
      await patchView(page, {
        sort: [
          { propertyId: all.Phase?.id, reversed: false },
          { propertyId: '__title', reversed: true },
        ],
      });
      await openTool(page, 'sort');
      await expect(sortEditor(page).locator('[data-sort]')).toHaveCount(2);
    },
    search: async (page) => {
      await tool(page, 'search').click();
      await header(page).getByRole('searchbox').fill('the sc');
      await expect(cards(page)).toHaveCount(2);
    },
  };

  for (const [scene, arrange] of Object.entries(SCENES)) {
    for (const scheme of ['light', 'dark'] as const) {
      test(`${scene}, ${scheme}`, async ({ page }, testInfo) => {
        const stage = STAGES[testInfo.project.name];
        if (!stage) throw new Error(`no stage for ${testInfo.project.name}`);
        await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
        await open(page);
        await showView(page, 'Task table');
        await expect(cards(page)).toHaveCount(6);
        await arrange(page);
        await page.waitForLoadState('networkidle');
        await page.evaluate(() => document.fonts.ready);
        // Let a sheet or a popover finish arriving.
        await page.waitForTimeout(400);
        mkdirSync(directory, { recursive: true });
        await page.screenshot({
          path: path.join(directory, `${scene}-${stage}-${scheme}.png`),
          // One pixel of the picture per pixel of the layout: the files stay small.
          scale: 'css',
        });
      });
    }
  }
});

test.describe('the file of a view', () => {
  /** Saves the view shown through a line of "…", and gives the name and the text of the file. */
  async function save(page: Page, line: string): Promise<{ name: string; text: string }> {
    await tool(page, 'more').click();
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.getByRole('menuitem', { name: line }).click(),
    ]);
    // Saved where the test keeps its files: a browser run elsewhere (WebKit) has no path of it here.
    const saved = test.info().outputPath(download.suggestedFilename());
    await download.saveAs(saved);
    // WebKit writes the spaces of a name it is given as underscores.
    const name = download.suggestedFilename().replaceAll('_', ' ');
    return { name, text: readFileSync(saved, 'utf8') };
  }

  test('"…" saves the cards the view shows, named and guarded, as a spreadsheet reads them', async ({
    page,
  }) => {
    await open(page);
    await showView(page, 'Task table');
    // The reader owns "Build".
    await page.evaluate(async () => {
      interface Store {
        board: { cardProperties: { id: string; name: string }[] };
        cards: { id: string; title: string }[];
        setCardProperty(cardId: string, propertyId: string, value: unknown): Promise<void>;
      }
      const { workspace } = (
        window as unknown as { fvociDev: { workspace: { board: Store; me: { id: string } } } }
      ).fvociDev;
      const store = workspace.board;
      const owner = store.board.cardProperties.find((property) => property.name === 'Owner');
      const build = store.cards.find((card) => card.title === 'Build');
      if (!owner || !build) throw new Error('no Owner, or no card "Build"');
      await store.setCardProperty(build.id, owner.id, workspace.me.id);
    });
    // The first row that names "Build" is its own; those after it come after it.
    await expect(cards(page).filter({ hasText: 'Build' }).first()).toBeVisible();

    const { name, text } = await save(page, 'Export to CSV');
    expect(name).toBe('Project schedule - Task table.csv');
    // UTF-8 said once at the start, then lines ended by CRLF.
    expect(text.startsWith('\uFEFF')).toBe(true);
    const lines = text.slice(1).split('\r\n');
    expect(lines[0]).toBe(
      '"Title","Status","Phase","Owner","Period","Comes after","Estimated hours","Milestone"',
    );
    expect(lines).toHaveLength(8);
    const build = lines.find((line) => line.startsWith('"Build"')) ?? '';
    // The owner by name, never by identifier; the card before it by its title; hours a number,
    // the only cell not quoted.
    expect(build).not.toMatch(/[0-9a-f]{8}-[0-9a-f]{4}-/);
    expect(build).toContain(',"Design the screens",80,"FALSE"');
    expect(build.split(',')[3]).toMatch(/^"[^"]+"$/);
    expect(lines.find((line) => line.startsWith('"Launch"'))).toMatch(/,4,"TRUE"$/);
  });

  test('"…" saves the dated cards the view shows as a calendar, each linked to its card', async ({
    page,
  }) => {
    await open(page);
    await showView(page, 'Task table');
    const { name, text } = await save(page, 'Export to a calendar (.ics)');
    expect(name).toBe('Project schedule - Task table.ics');
    expect(text.startsWith('BEGIN:VCALENDAR\r\nVERSION:2.0\r\n')).toBe(true);
    expect(text.endsWith('END:VCALENDAR\r\n')).toBe(true);
    const events = text.split('BEGIN:VEVENT\r\n').slice(1);
    expect(events.length).toBeGreaterThan(0);
    const origin = new URL(page.url()).origin;
    for (const event of events) {
      // A day is a date, a moment a time in UTC; each event leads back to its card.
      expect(event).toMatch(/^UID:[^\r]+@fvoci\r\n/);
      expect(event).toMatch(/\r\nDTSTART(;VALUE=DATE:\d{8}|:\d{8}T\d{6}Z)\r\n/);
      expect(event).toMatch(/\r\nSUMMARY:[^\r]+\r\n/);
      expect(event).toContain(`\r\nURL:${origin}/`);
    }
  });

  test('the file has the cards the search leaves, in the order of the view', async ({ page }) => {
    await open(page);
    await showView(page, 'Task table');
    // In the folded row the search takes the row, "…" with it, while it is open.
    test.skip((await layout(page)) !== 'row', 'the folded row has the search or "…", not both');
    await tool(page, 'search').click();
    await header(page).getByRole('searchbox', { name: 'Search cards' }).fill('the');
    await expect.poll(() => cards(page).count()).toBeLessThan(6);
    const shown = await cards(page).count();
    const { text } = await save(page, 'Export to CSV');
    const titles = text
      .slice(1)
      .split('\r\n')
      .slice(1, -1)
      .map((line) => line.split('","')[0]?.replace(/^"/, ''));
    expect(titles).toHaveLength(shown);
    for (const title of titles) expect(title?.toLowerCase()).toContain('the');
  });

  test('a public link offers no file of its view', async ({ page }) => {
    const boardId = '01930000-0000-7000-8000-00000000bb01';
    const base = `/api/v1/shared/${boardId}`;
    const stamps = { createdBy: '', modifiedBy: '', createdAt: 1, updatedAt: 1 };
    const board = {
      ...stamps,
      id: boardId,
      workspaceId: '',
      kind: 'board',
      title: 'Open plan',
      visibility: 'private',
      icon: '',
      description: '',
      cardProperties: [{ id: 'status', name: 'Status', type: 'select', options: [] }],
      properties: {},
    };
    const view = {
      ...stamps,
      id: '01930000-0000-7000-8000-00000000bb02',
      containerId: boardId,
      parentId: '',
      type: 'view',
      title: 'Table',
      body: null,
      fields: { viewType: 'table' },
    };
    const answers = new Map<string, object>([
      [base, board],
      [`${base}/blocks`, [view]],
      [`${base}/cards`, []],
    ]);
    await page.route('**/api/v1/**', async (route) => {
      const json = answers.get(new URL(route.request().url()).pathname);
      await route.fulfill(json ? { json } : { status: 404, json: { detail: 'not found' } });
    });
    await page.goto(`/shared/${boardId}?r=tok`);
    await expect(header(page)).toBeVisible();
    await expect(tool(page, 'views')).toHaveText('Table');
    // A reader of a public link may look at the board's insights, and nothing in "…" is
    // theirs but that: in the row they have a button and there is no "…".
    if ((await layout(page)) === 'row') {
      await expect(tool(page, 'insights')).toHaveCount(1);
      await expect(tool(page, 'more')).toHaveCount(0);
    } else {
      await tool(page, 'more').click();
      await expect(page.getByRole('menuitem')).toHaveText(['Insights']);
      await page.keyboard.press('Escape');
    }
    for (const name of ['Export to CSV', 'Export to a calendar (.ics)']) {
      await expect(page.getByRole('menuitem', { name })).toHaveCount(0);
    }
  });
});
