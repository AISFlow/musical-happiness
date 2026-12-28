/**
 * The header of a view, on the app with its in-memory backend: the whole row
 * and the folded one, the views and what is done to them, and what stays as
 * the window changes size. Its tools are in `view-tools.spec.ts`.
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
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { BoardViewFields } from '../src/lib/logic/wire.ts';

import { placeOf } from './address.ts';
import { cards, header, tool } from './board-insights.support.ts';
import { fitPane } from './kanban.support.ts';
import { camera } from './screens.ts';
import { dev } from './shell.support.ts';
import {
  SEED_VIEWS,
  addCondition,
  addSort,
  areWhole,
  boardAddress,
  closeTop,
  desktopOnly,
  fields,
  filterEditor,
  filterRows,
  hasLayout,
  isStored,
  isTitled,
  layout,
  listed,
  open,
  openTool,
  patchView,
  popover,
  properties,
  reordered,
  resize,
  searchField,
  sheet,
  showView,
  sortEditor,
  spillsNothing,
  storedView,
  tabTo,
  titleValue,
  type,
  undo,
  viewCommand,
} from './view-header.support.ts';

test.describe('the two rows', () => {
  test('a pane of 704 pixels has the whole header in one row, and nothing spills', async ({
    page,
  }) => {
    desktopOnly();
    await open(page, '/', 'Status board');
    // 1280 wide, the sidebar beside it: the pane is 1024.
    await hasLayout(page, 'row');

    // The name of the view on its button, whole.
    const named = async (): Promise<void> => {
      await expect(tool(page, 'views')).toHaveText('Status board');
      await areWhole(tool(page, 'views').locator('span'));
    };
    await fitPane(page, 992);
    await named();

    await fitPane(page, 704);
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
    await closeTop(page);
    await named();
    // "New" is in the row, and the row is as wide as its content.
    await expect(header(page).getByRole('button', { name: 'New', exact: true })).toBeVisible();
    await spillsNothing(page);
    expect((await header(page).boundingBox())?.height).toBe(48);

    // One pixel less and it folds.
    await fitPane(page, 703);
    await hasLayout(page, 'folded');
  });

  test('views of long names are whole in the list, the one shown on the button', async ({
    page,
  }) => {
    desktopOnly();
    await open(page);
    await fitPane(page, 992);
    // Long names for all five views of the board.
    const given = await (
      await dev(page)
    ).evaluate(async ({ backend }, id) => {
      const titles: Record<string, string> = {};
      for (const [at, view] of (await backend.views(id)).entries()) {
        const title = (titles[view.id] = `A longer view name ${String(at + 1)}`);
        await backend.patchView(id, view.id, { title });
      }
      return titles;
    }, placeOf(page.url()).boardId);
    const names = [1, 2, 3, 4, 5].map((at) => `A longer view name ${String(at)}`);
    await expect(tool(page, 'views')).toHaveText(given[placeOf(page.url()).viewId] ?? '');
    await tool(page, 'views').click();
    await expect(listed(page)).toHaveText(names);
    // No line is cut, nor the one that shows its buttons beside its name, and nothing spills.
    await listed(page).first().hover();
    await expect(page.locator('[data-line-tool][data-action="move-down"]').first()).toBeVisible();
    await areWhole(listed(page).locator('span'));
    await spillsNothing(page);

    // The last view, from the list: the button names it, and the list marks it.
    await listed(page).last().click();
    await expect(tool(page, 'views')).toHaveText('A longer view name 5');
    await tool(page, 'views').click();
    await expect(listed(page).last()).toHaveAttribute('aria-current', 'page');
    await expect(listed(page).first()).not.toHaveAttribute('aria-current');
  });

  test('a narrower pane folds the header, and "New" becomes a round button', async ({ page }) => {
    await open(page, '/', 'Status board');
    // A pane of 644: a window of 900 with the sidebar beside the board, or a device as
    // wide as an upright tablet (WebKit's "middle" is 834) made that much narrower.
    if (test.info().project.name === 'desktop') await resize(page, 900);
    else if ((await layout(page)) === 'row') await fitPane(page, 644);
    await hasLayout(page, 'folded');

    await expect(tool(page, 'views')).toContainText('Status board');
    for (const name of ['search', 'filter', 'more']) await expect(tool(page, name)).toBeVisible();
    for (const name of ['properties', 'group', 'sort']) await expect(tool(page, name)).toBeHidden();
    await expect(header(page).getByRole('link')).toHaveCount(0);

    // At the bottom of the board, on the right.
    const add = page.getByTestId('new-card');
    await expect(add).toBeVisible();
    await expect(add).toHaveAccessibleName('New');
    const place = await add.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const board = element.closest('[data-testid="board-page"]')?.getBoundingClientRect();
      return {
        width: box.width,
        height: box.height,
        round: parseFloat(getComputedStyle(element).borderRadius) >= 28,
        fromRight: (board?.right ?? 0) - box.right,
        fromBottom: (board?.bottom ?? 0) - box.bottom,
        inHeader: element.closest('[data-testid="view-header"]') !== null,
      };
    });
    const [size, edge] = [56, 16];
    const expected = { width: size, height: size, round: true, inHeader: false };
    expect(place).toEqual({ ...expected, fromRight: edge, fromBottom: edge });

    // It makes a card and opens it, like "New" in the row.
    await add.click();
    await expect(page.getByTestId('card-dialog')).toBeVisible();
  });
});

test.describe('in Korean', () => {
  test.use({ locale: 'ko-KR' });

  test('the whole row has its names in Korean, and does not spill at 704 pixels', async ({
    page,
  }) => {
    desktopOnly();
    await open(page, '/', 'Status board');
    await fitPane(page, 704);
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
    await expect.poll(async () => (await storedView(page)).title).toBe('Task table');

    // The address is the view: loaded on its own it shows the same one.
    await open(page, overview);
    await expect.poll(async () => (await storedView(page)).title).toBe('Task table');
    await expect(tool(page, 'views')).toHaveText('Task table');
    await tool(page, 'views').click();
    const shown = listed(page).filter({ hasText: 'Task table' });
    await expect(shown).toHaveAttribute('aria-current', 'page');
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
    await type(name, 'Mine');
    await expect(name).toBeHidden();
    await isTitled(page, 'Mine');
    await expect(header(page)).toContainText('Mine');

    // Escape leaves the name as it was.
    await viewCommand(page, 'rename');
    await name.fill('Not this');
    await name.press('Escape');
    await expect(name).toBeHidden();
    await expect.poll(async () => (await storedView(page)).title).toBe('Mine');

    // Copied: the copy is shown.
    const original = page.url();
    await viewCommand(page, 'duplicate');
    await expect(page).not.toHaveURL(original);
    await isTitled(page, 'Mine copy');
    await expect.poll(async () => (await fields(page)).shownProperties).toEqual(everyProperty);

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
  }) => {
    desktopOnly();
    await open(page);
    const first = page.url();
    const views = tool(page, 'views');
    await views.click();
    const table = listed(page).filter({ hasText: 'Task table' });
    const href = new URL((await table.getAttribute('href')) ?? '', page.url()).href;
    /** Takes the step that opens a new tab: the line's view is there, and this tab shows what it showed. */
    const newTab = async (step: () => Promise<void>): Promise<void> => {
      const [tab] = await Promise.all([context.waitForEvent('page'), step()]);
      await expect(tab).toHaveURL(href);
      await expect(tool(tab, 'views')).toHaveText('Task table');
      expect(page.url()).toBe(first);
      await expect(views).toHaveText('Gantt');
      await tab.close();
    };

    await newTab(() => table.click({ modifiers: ['ControlOrMeta'] }));
    await views.click();
    await newTab(() => table.click({ button: 'middle' }));

    // From the keys: Enter with Ctrl (⌘ on a Mac) on the line, as on a link.
    await closeTop(page);
    await expect(page.getByRole('menu', { name: 'Views' })).toHaveCount(0);
    await views.focus();
    await page.keyboard.press('Enter');
    await expect(listed(page).first()).toBeFocused();
    for (const _ of [1, 2, 3, 4]) await page.keyboard.press('ArrowDown');
    await expect(table).toBeFocused();
    await newTab(() => page.keyboard.press('ControlOrMeta+Enter'));
  });

  test('a view is renamed, copied and deleted by the keys alone', async ({ page }) => {
    desktopOnly();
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
    const question = page.getByRole('alertdialog');
    await choose(['End'], 'Delete view');
    await expect(question).toBeFocused();
    await closeTop(page);
    await expect(question).toHaveCount(0);
    await expect(views).toBeFocused();
    expect(page.url()).toBe(copy);

    // The question has the keys, then Cancel, then Delete.
    await choose(['End'], 'Delete view');
    await expect(question).toBeFocused();
    for (const button of ['Cancel', 'Delete']) {
      await page.keyboard.press('Tab');
      await expect(question.getByRole('button', { name: button })).toBeFocused();
    }
    await page.keyboard.press('Enter');
    await expect(page).not.toHaveURL(copy);
    await expect(views).not.toHaveText('Typed copy');
    await expect(views).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(listed(page).first()).toBeVisible();
    await expect(listed(page).filter({ hasText: 'Typed copy' })).toHaveCount(0);
  });

  test('a view is moved in the list by the keys alone, the list staying open', async ({ page }) => {
    desktopOnly();
    await open(page);
    const views = tool(page, 'views');
    await views.focus();
    await page.keyboard.press('Enter');
    await expect(listed(page)).toHaveText(SEED_VIEWS);
    const named = (name: string): Locator => listed(page).filter({ hasText: name });
    await expect(named('Gantt')).toBeFocused();
    // Alt and an arrow on the line, which keeps the focus where it goes.
    await page.keyboard.press('Alt+ArrowDown');
    const second = reordered(1, 0, 2, 3, 4);
    await expect(listed(page)).toHaveText(second);
    await expect(named('Gantt')).toBeFocused();
    await expect(page.getByText('Gantt is now 2 of 5')).toBeAttached();
    await page.keyboard.press('Alt+ArrowDown');
    await expect(listed(page)).toHaveText(reordered(1, 2, 0, 3, 4));
    await expect(page.getByText('Gantt is now 3 of 5')).toBeAttached();
    await page.keyboard.press('Alt+ArrowUp');
    await expect(listed(page)).toHaveText(second);
    await expect(named('Gantt')).toBeFocused();
    await isStored(page, second);
    // The arrows alone go from line to line, past the buttons at their ends.
    await page.keyboard.press('ArrowDown');
    await expect(named('Month calendar')).toBeFocused();
    await page.keyboard.press('ArrowUp');
    await page.keyboard.press('ArrowUp');
    await expect(named('Milestones')).toBeFocused();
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

  test('a view is moved by a click on the button at the end of its line, the list staying open', async ({
    page,
  }) => {
    desktopOnly();
    await open(page);
    await tool(page, 'views').click();
    const menu = page.getByRole('menu', { name: 'Views' });
    await listed(page).first().hover();
    const down = menu.locator('[data-line-tool][data-action="move-down"]').first();
    await expect(down).toHaveAttribute('title', 'Move Gantt down (Alt+↓)');
    // The mouse itself: a button that shows and lets a press through is found here alone.
    await down.click();
    const moved = reordered(1, 0, 2, 3, 4);
    await expect(listed(page)).toHaveText(moved);
    await expect(menu).toBeVisible();
    await expect(listed(page).filter({ hasText: 'Gantt' })).toBeFocused();
    await isStored(page, moved);
  });

  test('on a compact page the sheet of views moves one by the keys alone', async ({ page }) => {
    desktopOnly();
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
});

test.describe('a compact page', () => {
  test('menus are sheets, and the back button closes them', async ({ page }) => {
    test.skip(test.info().project.name !== 'mobile', 'the compact stage');
    await open(page, '/', 'Task table');
    const address = page.url();
    /** The browser's back closes the sheet, and the view stays. */
    const goBack = async (): Promise<void> => {
      await page.goBack();
      await expect(sheet(page)).toHaveCount(0);
      expect(page.url()).toBe(address);
    };
    /** What a finger presses is 44 pixels high at least. */
    const fits = async (target: Locator): Promise<void> => {
      expect((await target.boundingBox())?.height).toBeGreaterThanOrEqual(44);
    };

    // The list of views, with the buttons that move one.
    await tool(page, 'views').click();
    const named = { name: 'Task table', exact: true };
    await expect(sheet(page).getByRole('menuitem', named)).toBeVisible();
    await fits(sheet(page).getByRole('menuitem', { name: 'Move Task table up' }));
    await goBack();

    // The filter. Nothing in it has the focus: the keyboard waits to be asked for.
    await tool(page, 'filter').click();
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
    await fits(title.locator('[data-slot="filter-property"]'));
    await fits(title.locator('[data-slot="filter-condition"]'));
    await expect(titleValue(title)).toHaveCSS('font-size', '16px');
    await type(titleValue(title), 'scope');
    await expect(cards(page)).toHaveCount(1);
    await goBack();
    await expect(cards(page)).toHaveCount(1);

    // "…" and, from it, the sort: one sheet takes the place of the other, and back closes it.
    await tool(page, 'more').click();
    await expect(sheet(page)).toContainText('View menu');
    await sheet(page).locator('[data-action="sort"]').click();
    await expect(sortEditor(page)).toBeVisible();
    await expect(sheet(page)).toHaveCount(1);
    await addSort(page, 'Title');
    await goBack();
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
    await closeTop(page);

    await showView(page, 'By subject');
    await expect.poll(async () => (await storedView(page)).title).toBe('By subject');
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
    await searchField(page).fill('index');
    await expect.poll(() => cards(page).count()).toBeLessThan(before);
    await expect(cards(page).first()).toContainText('Why an index is fast');
  });
});

test.describe('while the window changes size', () => {
  /** Where the open popover is from a tool: how far below it, and how far beside it (0 or less: under it). */
  const anchored = (page: Page, name: string): Promise<{ below: number; across: number }> =>
    popover(page).evaluate((element, selector) => {
      const button = document.querySelector(selector)?.getBoundingClientRect();
      if (!button) throw new Error(`no ${selector}`);
      const box = element.getBoundingClientRect();
      const across = Math.max(button.left - box.right, box.left - button.right);
      return { below: box.top - button.bottom, across };
    }, `[data-tool="${name}"]`);

  test('what is open stays open, and what was typed stays typed', async ({ page }) => {
    desktopOnly();
    await open(page, '/', 'Task table');
    await tool(page, 'search').click();
    const field = searchField(page);
    await field.fill('e');
    await expect(cards(page)).toHaveCount(6);
    await field.fill('the sc');
    await expect(cards(page)).toHaveCount(2);

    // The filter open in the whole row, with a text typed and not yet saved.
    await openTool(page, 'filter');
    const text = titleValue(await addCondition(page, 'Title', 'contains'));
    const holds = async (...values: string[]): Promise<void> => {
      const contains = { propertyId: 'title', condition: 'contains', values };
      await expect.poll(async () => (await fields(page)).filter.filters).toEqual([contains]);
    };
    await text.pressSequentially('scope');
    await holds();

    // Narrower: the row folds. The popover is the same one, and so is the field in it.
    const kept = await text.elementHandle();
    const isKept = (): Promise<boolean> => text.evaluate((element, one) => element === one, kept);
    await resize(page, 900);
    await hasLayout(page, 'folded');
    await expect(filterEditor(page)).toBeVisible();
    await expect(popover(page)).toHaveCount(1);
    await expect(text).toHaveValue('scope');
    await expect(text).toBeFocused();
    expect(await isKept()).toBe(true);
    // The search text is there too, and the folded row shows it.
    await expect(field).toHaveValue('the sc');
    await expect(field).toBeVisible();

    // Compact: the popover becomes a sheet. It is built anew; the text was saved on the way.
    await resize(page, 500);
    await expect(sheet(page)).toBeVisible();
    await expect(popover(page)).toHaveCount(0);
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
    await resize(page, 700);
    await expect(sheet(page)).toHaveCount(0);
    await expect(popover(page)).toHaveCount(1);
    await expect(text).toHaveValue('scope');
    await resize(page, 1280);
    await hasLayout(page, 'row');
    await expect(filterEditor(page)).toBeVisible();
    await expect(field).toHaveValue('the sc');
    // The popover is next to the button it belongs to.
    const { below } = await anchored(page, 'filter');
    expect(below).toBeGreaterThanOrEqual(0);
    expect(below).toBeLessThan(16);
  });

  test('a tool opened from "…" stays open, next to "…" or to its own button', async ({ page }) => {
    desktopOnly();
    await open(page, '/', 'Status board');
    await resize(page, 900);
    await hasLayout(page, 'folded');
    await openTool(page, 'sort');
    await expect(sortEditor(page)).toBeVisible();
    /** Waits until the popover is under this button. */
    const isUnder = async (name: string): Promise<void> => {
      await expect.poll(async () => (await anchored(page, name)).below).toBeLessThan(16);
      await expect.poll(async () => (await anchored(page, name)).across).toBeLessThanOrEqual(0);
    };
    // Under "…", which is where it was opened from.
    await isUnder('more');

    // The pane widens: the sort has its own button now, and the popover is under that.
    await resize(page, 1300);
    await hasLayout(page, 'row');
    await expect(page.getByTestId('new-card')).toHaveText(/New/);
    await expect(sortEditor(page)).toBeVisible();
    await expect(tool(page, 'sort')).toBeVisible();
    await isUnder('sort');

    // The name of a view being typed outlives the surface it is typed on.
    await closeTop(page);
    await resize(page, 700);
    await hasLayout(page, 'folded');
    await viewCommand(page, 'rename');
    const name = page.getByRole('textbox', { name: 'View name' });
    await name.fill('Half typed');
    await resize(page, 500);
    await expect(sheet(page)).toBeVisible();
    await expect(name).toHaveValue('Half typed');
    await resize(page, 700);
    await expect(sheet(page)).toHaveCount(0);
    await expect(name).toHaveValue('Half typed');
    await expect.poll(async () => (await storedView(page)).title).toBe('Status board');
    await name.press('Enter');
    await isTitled(page, 'Half typed');
  });
});

/**
 * The pictures of the view header, into `target/screens/view-header/`: every
 * scene at the stage of the project that runs, light and dark. Only with
 * `FVOCI_SCREENS=1`:
 *
 *   FVOCI_SCREENS=1 pnpm exec playwright test e2e/view-header.spec.ts -g pictures
 */
test.describe('pictures', () => {
  test.skip(!process.env.FVOCI_SCREENS, 'set FVOCI_SCREENS=1 to take the pictures');

  const menuOf = async (page: Page, opening: Promise<void>): Promise<void> => {
    await opening;
    await expect(page.getByRole('menuitem').first()).toBeVisible();
  };
  const SCENES: Record<string, (page: Page) => Promise<void>> = {
    header: () => Promise.resolve(),
    views: (page) => menuOf(page, tool(page, 'views').click()),
    more: (page) => menuOf(page, tool(page, 'more').click()),
    group: (page) => menuOf(page, openTool(page, 'group')),
    properties: async (page) => {
      await openTool(page, 'properties');
      await expect(page.getByTestId('properties-panel')).toBeVisible();
    },
    filter: async (page) => {
      const { Phase, Period } = await properties(page);
      if (!Phase || !Period) throw new Error('the seed has no such properties');
      const phases = ['Planning', 'Building'].map((name) => Phase.options[name] ?? '');
      const filters: BoardViewFields['filter']['filters'] = [
        { propertyId: Phase.id, condition: 'includes', values: phases },
        { propertyId: 'title', condition: 'contains', values: ['the'] },
        { propertyId: Period.id, condition: 'isBefore', values: ['2026-12-24'] },
        { propertyId: Period.id, condition: 'isSet', values: [] },
      ];
      await patchView(page, { filter: { operation: 'and', filters } });
      await openTool(page, 'filter');
      await expect(filterRows(page)).toHaveCount(4);
    },
    sort: async (page) => {
      const propertyId = (await properties(page)).Phase?.id ?? '';
      const byTitle = { propertyId: '__title', reversed: true };
      await patchView(page, { sort: [{ propertyId, reversed: false }, byTitle] });
      await openTool(page, 'sort');
      await expect(sortEditor(page).locator('[data-sort]')).toHaveCount(2);
    },
    search: async (page) => {
      await tool(page, 'search').click();
      await searchField(page).fill('the sc');
      await expect(cards(page)).toHaveCount(2);
    },
  };

  for (const [scene, arrange] of Object.entries(SCENES)) {
    for (const scheme of ['light', 'dark'] as const) {
      test(`${scene}, ${scheme}`, async ({ page }) => {
        const shoot = await camera(page, 'view-header', scheme);
        await open(page, '/', 'Task table');
        await expect(cards(page)).toHaveCount(6);
        await arrange(page);
        await shoot(scene);
      });
    }
  }
});
