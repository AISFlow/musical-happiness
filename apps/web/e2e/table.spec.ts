/**
 * The table view, end to end, on the in-memory backend. Every test runs at
 * the three stages (the projects `desktop`, `middle`, `mobile`) unless it
 * says otherwise. Widening and moving its columns and rows is in
 * `table-moves.spec.ts`.
 *
 * The tests find boards, views, rows and columns by what they are called and
 * read what was stored through the development handle (`window.fvociDev`),
 * so they do not depend on how the sidebar or the header of a view is drawn.
 */
import { expect, test, type Page } from '@playwright/test';

import { boardPath } from './address.ts';
import { seenResized } from './kanban.support.ts';
import { clipboardPermissions, primaryKey, primaryName, tabKey } from './keyboard.support.ts';
import { camera } from './screens.ts';
import { scrollTo } from './scroll.support.ts';
import { type Dev, dev } from './shell.support.ts';
import {
  CUSTOMERS,
  ISSUES,
  SCHEDULE,
  TITLE,
  addCards,
  calculation,
  cardRows,
  cellOf,
  centre,
  columnId,
  columnsOf,
  groupAt,
  header,
  keeps,
  listOf,
  menuItem,
  openHeaderMenu,
  openRowMenu,
  openUnsortedView,
  openView,
  patchView,
  pinnedWidth,
  press,
  roomOf,
  rowId,
  rowOf,
  rowTitles,
  scrolledTo,
  storedCard,
  storedCards,
  storedOrder,
  storedView,
  surface,
  table,
  titleCell,
  undo,
} from './table.support.ts';

test.use({
  permissions: async ({ browserName }, use) => {
    await use(clipboardPermissions(browserName));
  },
});

test.describe('what the table shows', () => {
  test('the columns of the view in its order, a row per card, and their values', async ({
    page,
  }) => {
    const opened = await openUnsortedView(page, ...SCHEDULE);
    const fields = await storedView(page, opened);

    await expect(table(page)).toHaveAttribute('role', 'grid');
    const shown = await columnsOf(table(page).locator('[data-kind="header"]'));
    expect(shown).toEqual([TITLE, ...fields.shownProperties]);
    await expect(header(page, 'Name')).toBeVisible();
    for (const name of ['Status', 'Phase', 'Estimated hours']) {
      await expect(header(page, name)).toHaveCount(1);
    }

    // The view has no sort: the rows stand in the manual order of the board's cards.
    const cards = await storedCards(page, opened);
    const byId = new Map(cards.map((card) => [card.id, card.title]));
    const order = await storedOrder(page, opened);
    expect(await rowTitles(page)).toEqual(order.map((id) => byId.get(id)));

    const id = await rowId(page, 'Design the screens');
    await expect(cellOf(page, id, await columnId(page, 'Status'))).toHaveText('In progress');
    await expect(cellOf(page, id, await columnId(page, 'Phase'))).toContainText('Planning');
  });

  test('the title column, the heading row and the summary row stay put while the rest scrolls', async ({
    page,
  }) => {
    const opened = await openView(page, ...CUSTOMERS);
    await addCards(page, opened, 40);
    await expect(cardRows(page)).toHaveCount(45);
    const room = await roomOf(page);
    expect(room.x).toBeGreaterThan(200);
    expect(room.y).toBeGreaterThan(300);
    await expect(table(page)).not.toHaveAttribute('data-scrolled');

    await table(page).evaluate((element) => {
      element.scrollLeft = 200;
      element.scrollTop = 300;
    });
    await expect(table(page)).toHaveAttribute('data-scrolled', '');

    const places = await table(page).evaluate((element) => {
      const box = element.getBoundingClientRect();
      const of = (selector: string): DOMRect | undefined =>
        element.querySelector(selector)?.getBoundingClientRect();
      const rowTitle = [...element.querySelectorAll('[data-kind="title"]')]
        .map((cell) => cell.getBoundingClientRect())
        .find((rect) => rect.top > box.top + 100);
      return {
        left: box.left,
        top: box.top,
        bottom: box.top + element.clientHeight,
        headingTitle: of('[data-sticky="top"] [data-pinned]'),
        heading: of('[data-sticky="top"]'),
        summary: of('[data-sticky="bottom"]'),
        summaryTitle: of('[data-sticky="bottom"] [data-pinned]'),
        rowTitle,
      };
    });
    // x = 0 of the table, wherever the shell puts the table on the page.
    for (const title of [places.rowTitle, places.headingTitle, places.summaryTitle]) {
      expect(title?.left).toBeCloseTo(places.left, 0);
    }
    expect(places.heading?.top).toBeCloseTo(places.top, 0);
    expect(places.summary?.bottom).toBeCloseTo(places.bottom, 0);
    // Poll a visible title cell inside the scrollport: the first row is scrolled
    // above the fold and skipped by `content-visibility: auto`, which stalls its
    // `::after` opacity transition mid-flight in WebKit.
    const shadow = (): Promise<string> =>
      table(page).evaluate((element) => {
        const box = element.getBoundingClientRect();
        const visibleTitle = [...element.querySelectorAll('[data-kind="title"]')].find(
          (cell) => cell.getBoundingClientRect().top > box.top + 100,
        );
        return visibleTitle ? getComputedStyle(visibleTitle, '::after').opacity : '';
      });
    await expect.poll(shadow).toBe('1');

    // The other columns pass under the title column: the first of them starts left of its right edge.
    const stage = await header(page, 'Stage').evaluate((cell) => cell.getBoundingClientRect().left);
    expect(stage).toBeLessThan(places.headingTitle?.right ?? 0);
  });

  test('the title column is as wide as the reader made it, but never more than half of the pane', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    await patchView(page, opened, { columnWidths: { [TITLE]: 452 } });
    await keeps(page, opened, { columnWidths: { [TITLE]: 452 } });
    const pane = await table(page).evaluate((element) => element.clientWidth);
    expect(await pinnedWidth(page)).toBeCloseTo(Math.min(452, pane / 2), 0);
  });

  test('without a width of its own the title column follows the pane: 160, 224 or 352 pixels', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    // Take the reader's width away, as a view that never had one.
    await patchView(page, opened, { columnWidths: {} });
    for (const [pane, expected] of [
      [300, 150],
      [400, 160],
      [600, 224],
      [1100, 352],
    ] as const) {
      // The pane is given its width directly: what the shell leaves of the window is its business.
      await table(page).evaluate((element, width) => {
        const container = element.closest<HTMLElement>('main') ?? element.parentElement;
        if (!container) return;
        container.style.flex = 'none';
        container.style.width = `${width}px`;
      }, pane);
      await expect.poll(() => pinnedWidth(page)).toBe(expected);
    }
  });
});

test.describe('editing a cell', () => {
  test('a text: pressing the cell gives a field, Enter stores it, undo takes it back, and Escape gives up what was typed', async ({
    page,
  }) => {
    const opened = await openView(page, ...CUSTOMERS);
    const id = await rowId(page, 'Customer A');
    const contactName = await columnId(page, 'Contact name');
    const contact = cellOf(page, id, contactName);
    await expect(contact).toHaveText('Purchasing');
    // Nothing is an editor until a cell is pressed.
    await expect(table(page).locator('input')).toHaveCount(0);

    await press(contact);
    const field = contact.locator('input');
    await expect(field).toBeFocused();
    await expect(table(page).locator('input')).toHaveCount(1);
    await field.fill('Northwind');
    await page.keyboard.press('Enter');

    await expect(contact).toHaveText('Northwind');
    await expect(table(page).locator('input')).toHaveCount(0);
    await expect(contact).toBeFocused();
    await expect
      .poll(async () => (await storedCard(page, opened, id))?.fields)
      .toMatchObject({ properties: { [contactName]: 'Northwind' } });

    await page.keyboard.press(await primaryKey(page, 'z'));
    await expect(contact).toHaveText('Purchasing');

    await press(contact);
    await field.fill('Never stored');
    await page.keyboard.press('Escape');
    await expect(contact).toHaveText('Purchasing');
    await expect(contact).toBeFocused();
  });

  test('a select: pressing the cell opens the options, choosing one stores it, and undo takes it back', async ({
    page,
  }) => {
    await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Design the screens');
    const phase = cellOf(page, id, await columnId(page, 'Phase'));
    await expect(phase).toContainText('Planning');

    await press(phase);
    // A sheet on a compact page, a popover elsewhere: lib/layout/presentation.ts.
    const expected = test.info().project.name === 'mobile' ? 'sheet' : 'popover';
    const picker = page.locator(`[data-presentation="${expected}"]`);
    await expect(picker).toBeVisible();
    await picker.getByText('Building').click();

    await expect(picker).toBeHidden();
    await expect(phase).toContainText('Building');
    // The cell is back to showing: no trigger of a picker is left in it.
    await expect(phase.locator('button')).toHaveCount(0);

    await undo(page);
    await expect(phase).toContainText('Planning');
  });

  test('a checkbox: pressing the cell ticks it at once, and undo takes it back', async ({
    page,
  }) => {
    await openView(page, 'Meeting notes', 'All meetings');
    const id = await rowId(page, 'Design review');
    const done = cellOf(page, id, await columnId(page, 'Decisions made'));
    const box = done.getByRole('checkbox');
    const before = await box.isChecked();
    await press(done);
    await expect(box).toBeChecked({ checked: !before });
    await undo(page);
    await expect(box).toBeChecked({ checked: before });
  });

  test('the title: edited in place', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Agree on the scope');
    const title = titleCell(page, id).locator('[data-slot="row-title"]');
    // On the title: the start of the cell is the box that selects the row.
    await title.click();
    const field = titleCell(page, id).locator('input');
    await expect(field).toBeFocused();
    await expect(field).toHaveValue('Agree on the scope');
    await field.fill('Define the scope');
    await page.keyboard.press('Enter');

    await expect(title).toHaveText('Define the scope');
    await expect
      .poll(async () => (await storedCard(page, opened, id))?.title)
      .toBe('Define the scope');
    await page.keyboard.press(await primaryKey(page, 'z'));
    await expect(title).toHaveText('Agree on the scope');
  });

  test('a value that comes from the card itself is not edited', async ({ page }) => {
    await openView(page, ...CUSTOMERS);
    const id = await rowId(page, 'Customer A');
    await press(cellOf(page, id, await columnId(page, 'Last changed at')));
    await expect(table(page).locator('input')).toHaveCount(0);
    await expect(page.locator('[data-presentation]')).toHaveCount(0);
  });
});

test.describe('rows', () => {
  test('"+ New" makes a row and puts the caret in its title', async ({ page }) => {
    const opened = await openUnsortedView(page, ...SCHEDULE);
    await expect(cardRows(page)).toHaveCount(6);
    await table(page).getByRole('button', { name: '+ New' }).click();

    await expect(cardRows(page)).toHaveCount(7);
    const field = cardRows(page).last().locator('[data-kind="title"] input');
    await expect(field).toBeFocused();
    await field.fill('Write the report');
    await page.keyboard.press('Enter');
    expect((await rowTitles(page)).at(-1)).toBe('Write the report');
    await expect.poll(() => storedCard(page, opened, 'Write the report')).toBeDefined();
    // The summary row counts it.
    await expect(calculation(page, TITLE)).toContainText('7');
  });

  test('the menu of a row copies the address of its card, makes a copy of it, and deletes it, and undo brings it back', async ({
    page,
  }) => {
    const { boardId, viewId } = await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Design the screens');
    await openRowMenu(page, id, 'copyLink');
    await expect(page.getByTestId('table-status')).toHaveText('Copied!');
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    expect(new URL(copied).pathname).toBe(boardPath(boardId, viewId, id));

    await openRowMenu(page, id, 'delete');
    await expect(rowOf(page, id)).toHaveCount(0);
    await expect(cardRows(page)).toHaveCount(5);
    await undo(page);
    await expect(rowOf(page, id)).toHaveCount(1);
    await expect(cardRows(page)).toHaveCount(6);

    await openRowMenu(page, id, 'duplicate');
    await expect(cardRows(page)).toHaveCount(7);
    const titles = await rowTitles(page);
    expect(titles.filter((title) => title === 'Design the screens')).toHaveLength(2);
  });

  test('a row opens its card: by "Open" where the device hovers, and from its menu', async ({
    page,
  }) => {
    await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Design the screens');
    const open = rowOf(page, id).locator('a[data-open-card]');
    const opens = async (): Promise<void> => {
      await expect(page.getByTestId('card-dialog')).toBeVisible();
      await expect(page).toHaveURL(new RegExp(`/${id}$`));
    };

    if (test.info().project.name === 'desktop') {
      // Hidden until the pointer is over the row.
      await expect(open).toHaveCSS('opacity', '1');
      const group = open.locator('xpath=..');
      await expect(group).toHaveCSS('opacity', '0');
      await titleCell(page, id).hover();
      await expect(group).toHaveCSS('opacity', '1');
      await open.click();
      await opens();
      await page.goBack();
      await expect(page.getByTestId('card-dialog')).toBeHidden();
    } else {
      // No hover: the button of the menu is always there, and the menu opens the card.
      await expect(open).toBeHidden();
      await expect(rowOf(page, id).locator('[data-more]')).toBeVisible();
    }

    await openRowMenu(page, id, 'open');
    await opens();
  });

  test('a finger gets room: rows and their buttons are 44 pixels where the pointer is coarse', async ({
    page,
  }) => {
    await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Design the screens');
    const { box: row } = await centre(rowOf(page, id));
    if (test.info().project.name === 'desktop') {
      expect(row.height).toBeGreaterThanOrEqual(36);
      return;
    }
    expect(row.height).toBeGreaterThanOrEqual(44);
    const { box: more } = await centre(rowOf(page, id).locator('[data-more]'));
    expect(more.width).toBeGreaterThanOrEqual(44);
    expect(more.height).toBeGreaterThanOrEqual(44);
  });
});

test.describe('groups', () => {
  test('a heading per group with its count; folding hides its rows and the view keeps that', async ({
    page,
  }) => {
    const opened = await openView(page, ...ISSUES);
    const groups = table(page).locator('[data-group-header]');
    await expect(groups).not.toHaveCount(0);
    const counts = await groups.evaluateAll((all) =>
      all.map((group) =>
        Number(group.querySelector('[data-slot="group-count"] [aria-hidden]')?.textContent),
      ),
    );
    expect(counts.reduce((sum, count) => sum + count, 0)).toBe(await cardRows(page).count());
    // The group of cards without a value is hidden in this view, and so not drawn.
    await expect(table(page).locator('[data-row="group:"]')).toHaveCount(0);

    const { heading, optionId, titles } = await groupAt(page, 0);
    const size = counts[0] ?? 0;
    expect(size).toBeGreaterThan(0);
    await expect(titles).toHaveCount(size);

    const name = ((await heading.locator('[data-slot="group-name"]').textContent()) ?? '').trim();
    await heading.getByRole('button', { name: `Collapse ${name}` }).click();
    await expect(titles).toHaveCount(0);
    // The heading still says how many there are.
    const count = heading.locator('[data-slot="group-count"] [aria-hidden]');
    await expect(count).toHaveText(String(size));
    await keeps(page, opened, { collapsedGroups: [optionId] });

    await heading.getByRole('button', { name: `Expand ${name}` }).click();
    await expect(titles).toHaveCount(size);
    await keeps(page, opened, { collapsedGroups: [] });
  });

  test('"+" on a group, and "+ New" at its foot, make a card with the value of the group', async ({
    page,
  }) => {
    for (const [openIssues, at, title] of [
      [openUnsortedView, 1, 'Grouped card'],
      // In a sorted view, where the new row stands by its sort.
      [openView, 0, 'At the foot'],
    ] as const) {
      const opened = await openIssues(page, ...ISSUES);
      const { groupBy = '' } = await storedView(page, opened);
      const { heading, optionId, titles } = await groupAt(page, at);
      const size = await titles.count();
      const foot = listOf(page, optionId).getByRole('button', { name: '+ New' });
      await (at === 0 ? foot : heading.locator('[data-group-add]')).click();
      await expect(titles).toHaveCount(size + 1);
      const field = listOf(page, optionId).locator('input');
      await expect(field).toBeFocused();
      // In the manual order the new row is the last of its group.
      if (at === 1) await expect(titles.last().locator('input')).toBeFocused();
      await field.fill(title);
      await page.keyboard.press('Enter');
      await expect
        .poll(async () => (await storedCard(page, opened, title))?.fields.properties[groupBy])
        .toBe(optionId);
      // The calculation still counts every card, not those of one group.
      const total = await cardRows(page).count();
      await expect(calculation(page, TITLE)).toContainText(String(total));
    }
  });
});

test.describe('the summary row', () => {
  /** The numbers a column shows, a cell without one as 0. */
  async function numbersOf(page: Page, column: string): Promise<number[]> {
    const cells = table(page).locator(`[data-kind="value"][data-col="${column}"]`);
    return (await cells.allTextContents()).map((text) => Number.parseFloat(text) || 0);
  }

  test('shows the calculation the view has for a column', async ({ page }) => {
    await openView(page, ...SCHEDULE);
    const hours = await columnId(page, 'Estimated hours');
    const cell = calculation(page, hours);
    await expect(cell).toHaveAttribute('data-calculation', 'sum');
    await expect(cell.locator('[data-slot="calculation-name"]')).toHaveText('Sum');
    const sum = (await numbersOf(page, hours)).reduce((total, each) => total + each, 0);
    await expect(cell.locator('[data-slot="calculation-result"]')).toHaveText(String(sum));
    // The title column counts the cards unless the view says otherwise.
    await expect(calculation(page, TITLE)).toHaveText(/Count\s*6/);
  });

  test('pressing a cell of it offers the calculations of the kind, and choosing one shows its result', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    const hours = await columnId(page, 'Estimated hours');
    const status = await columnId(page, 'Status');

    await press(calculation(page, status));
    await expect(menuItem(page, 'countUniqueValue')).toBeVisible();
    // A select has no sum.
    await expect(menuItem(page, 'sum')).toHaveCount(0);
    await menuItem(page, 'countUniqueValue').click();
    await expect(calculation(page, status)).toHaveText(/Unique\s*3/);
    await keeps(page, opened, { columnCalculations: { [status]: 'countUniqueValue' } });

    const name = calculation(page, hours).locator('[data-slot="calculation-name"]');
    const result = calculation(page, hours).locator('[data-slot="calculation-result"]');
    await press(calculation(page, hours));
    await expect(menuItem(page, 'sum')).toBeVisible();
    await menuItem(page, 'max').click();
    await expect(name).toHaveText('Max');
    await expect(result).toHaveText(String(Math.max(...(await numbersOf(page, hours)))));
    await undo(page);
    await expect(name).toHaveText('Sum');
  });

  // On a page of its own: a change of the view, an undo too, scrolls the table back to its start
  // once it is made and once it is answered, and a press in between misses a column on the right.
  test('a checkbox column can count its ticks', async ({ page }) => {
    await openView(page, ...SCHEDULE);
    const milestone = await columnId(page, 'Milestone');
    const cell = calculation(page, milestone);
    await press(cell);
    await menuItem(page, 'countChecked').click();
    // Before, it shows the share of them, "Checked 17%".
    await expect(cell).toHaveAttribute('data-calculation', 'countChecked');
    const boxes = table(page).locator(`[data-kind="checkbox"][data-col="${milestone}"]`);
    const ticked = await boxes.locator('[role="checkbox"][aria-checked="true"]').count();
    await expect(cell).toHaveText(new RegExp(`Checked\\s*${ticked}$`));
  });
});

test.describe('a board the reader may only look at', () => {
  test('nothing that changes it is offered', async ({ page }) => {
    const opened = await openView(page, 'Study notes', 'Still to review');
    // Group the view as an editor of the board so folding a group can be checked without edit rights.
    const handle = await dev(page);
    await handle.evaluate(async (given, { boardId, viewId }) => {
      const board = await given.backend.container(boardId);
      const subject = board.cardProperties.find((property) => property.name === 'Subject');
      if (!subject) throw new Error('no Subject property');
      const visibleGroups = subject.options.map((option) => option.id);
      await given.someoneElse().patchView(boardId, viewId, {
        updatedFields: { groupBy: subject.id, visibleGroups, hiddenGroups: [''] },
      });
    }, opened);
    await expect(table(page).locator('[data-group-header]').first()).toBeVisible();
    await expect(table(page)).toHaveAttribute('aria-readonly', 'true');
    await expect(cardRows(page)).not.toHaveCount(0);

    await expect(table(page).getByRole('button', { name: '+ New' })).toHaveCount(0);
    for (const tool of ['[data-group-add]', '[data-resize]', '[data-drag-item]']) {
      await expect(table(page).locator(tool)).toHaveCount(0);
    }

    // A heading has no menu.
    await header(page, 'Name').click({ position: { x: 10, y: 12 } });
    await expect(surface(page)).toHaveCount(0);
    // A cell does not turn into an editor.
    const id = (await cardRows(page).first().getAttribute('data-row')) ?? '';
    await press(cellOf(page, id, await columnId(page, 'Subject')));
    await expect(page.locator('[data-presentation]')).toHaveCount(0);
    await titleCell(page, id).click({ position: { x: 6, y: 12 } });
    await expect(table(page).locator('input')).toHaveCount(0);
    // The summary row shows, and offers nothing.
    await calculation(page, TITLE).click();
    await expect(surface(page)).toHaveCount(0);

    // The menu of a row opens the card and copies its address, nothing more.
    await openRowMenu(page, id);
    for (const offered of ['open', 'copyLink']) await expect(menuItem(page, offered)).toBeVisible();
    for (const not of ['delete', 'duplicate']) await expect(menuItem(page, not)).toHaveCount(0);
    await page.keyboard.press('Escape');

    // Folding a group is not a change of the view: it works, and nothing is stored.
    const { heading, titles } = await groupAt(page, 0);
    await expect(titles).not.toHaveCount(0);
    await heading.getByRole('button', { name: /^Collapse / }).click();
    await expect(titles).toHaveCount(0);
    await expect.poll(async () => (await storedView(page, opened)).collapsedGroups).toEqual([]);
  });
});

test.describe('when the window changes size', () => {
  test('the place the table is scrolled to stays, across the three stages and back', async ({
    page,
  }) => {
    const opened = await openView(page, ...CUSTOMERS);
    await addCards(page, opened, 60);
    await expect(cardRows(page)).toHaveCount(65);
    const start = page.viewportSize() ?? { width: 1280, height: 720 };
    const scroller = await table(page).elementHandle();
    const place = { x: 180, y: 420 };
    await scrollTo(table(page), place.x, place.y);
    await scrolledTo(page, place);

    // Compact, medium, expanded, turned on its side, and back to where it began.
    for (const size of [
      { width: 412, height: 839 },
      { width: 626, height: 890 },
      { width: 890, height: 626 },
      { width: 1280, height: 720 },
      { width: 626, height: 890 },
      start,
    ]) {
      await page.setViewportSize(size);
      await scrolledTo(page, place, `${size.width}×${size.height}`);
    }
    // The same element all along: nothing was drawn anew.
    expect(await table(page).evaluate((element, before) => element === before, scroller)).toBe(
      true,
    );
  });

  test('a place the wider window cannot hold comes back when the window narrows again', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 30);
    await page.setViewportSize({ width: 900, height: 500 });
    await expect(cardRows(page)).toHaveCount(36);
    const room = await roomOf(page);
    expect(room.x).toBeGreaterThan(150);
    expect(room.y).toBeGreaterThan(200);
    const place = { x: Math.min(300, room.x), y: 200 };
    await scrollTo(table(page), place.x, place.y);
    await scrolledTo(page, place);

    // A window changes size in a frame of its own, in which the page's observers are told of
    // it. A size the test sets and reads at once is laid out between two frames: the place is
    // cut where no observer sees it, and a window narrowed again before the next frame was
    // never wide to them.
    const resize = (width: number, height: number): Promise<void> =>
      seenResized(table(page), () => page.setViewportSize({ width, height }));

    // In a window this large the whole table fits, under the header and the row of quick
    // filters: there is nothing to scroll.
    await resize(2400, 2200);
    await scrolledTo(page, { x: 0, y: 0 });
    await resize(900, 500);
    await scrolledTo(page, place);

    // What the reader scrolls to in the large window is theirs: it is not undone later.
    await resize(1400, 500);
    await scrollTo(table(page), 0, 40);
    await scrolledTo(page, { x: 0, y: 40 });
    await resize(900, 500);
    await scrolledTo(page, { x: 0, y: 40 });
  });

  test('a window turned on its side and back keeps the sideways place', async ({ page }) => {
    // The sizes at which a device lost the place, with the page's own observers
    // in their own order: the stage changes with the turn, and the table's pane
    // with it.
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 5);
    const turn = async (width: number, height: number, stage: string): Promise<void> => {
      await page.setViewportSize({ width, height });
      await expect(page.locator('[data-stage]').first()).toHaveAttribute('data-stage', stage);
    };
    await turn(626, 890, 'medium');
    await scrollTo(table(page), 100, 0);
    await scrolledTo(page, { x: 100 });
    await turn(890, 626, 'expanded');
    expect((await roomOf(page)).x).toBeGreaterThanOrEqual(100);
    await scrolledTo(page, { x: 100 });
    await turn(626, 890, 'medium');
    await scrolledTo(page, { x: 100 });
  });

  test('only WebKit is told to leave the table where it is when something above grows', async ({
    page,
    browserName,
  }) => {
    await openView(page, 'Project schedule', 'Task table');
    // Its scroll anchoring moves the table a pixel and back after a resize (styles/app.css,
    // `webkit:`); the other engines keep theirs, and with it what is read in place.
    expect(await table(page).evaluate((element) => getComputedStyle(element).overflowAnchor)).toBe(
      browserName === 'webkit' ? 'none' : 'auto',
    );
  });

  test('a layout that is one beat late does not cost the sideways place', async ({ page }) => {
    // What a device did: the window widens, the pane is laid
    // out once at the width the old stage gives it (wide enough to cut the
    // scroll position), and only then a script narrows it to its real width.
    const opened = await openView(page, ...SCHEDULE);
    await addCards(page, opened, 5);
    await page.setViewportSize({ width: 900, height: 600 });
    expect((await roomOf(page)).x).toBeGreaterThan(150);
    await scrollTo(table(page), 120, 0);
    await scrolledTo(page, { x: 120 });

    const cut = await table(page).evaluate(
      (element) =>
        new Promise<number>((resolve) => {
          const pane = element.closest<HTMLElement>('main') ?? element.parentElement;
          if (!pane) throw new Error('the table has no pane');
          let seen = -1;
          // As the page's own observer does: it sees the wide box after the
          // layout, and narrows it in answer.
          const observer = new ResizeObserver(() => {
            if (seen !== -1) return;
            seen = element.scrollLeft;
            pane.style.flex = '';
            pane.style.width = '';
            observer.disconnect();
            resolve(seen);
          });
          pane.style.flex = 'none';
          pane.style.width = '3000px';
          observer.observe(pane);
        }),
    );
    // The browser did cut the position in the layout in between.
    expect(cut).toBeLessThan(120);
    await scrolledTo(page, { x: 120 });
  });

  test('a field being typed in keeps its text and the caret', async ({ page }) => {
    await openView(page, ...CUSTOMERS);
    const start = page.viewportSize() ?? { width: 1280, height: 720 };
    const id = await rowId(page, 'Customer A');
    const contact = cellOf(page, id, await columnId(page, 'Contact name'));
    await press(contact);
    const field = contact.locator('input');
    await field.fill('Half typ');
    for (const size of [{ width: 412, height: 839 }, { width: 890, height: 626 }, start]) {
      await page.setViewportSize(size);
      await expect(field).toBeFocused();
    }
    await page.keyboard.type('ed');
    await expect(field).toHaveValue('Half typed');
  });
});

test.describe('with the keyboard alone', () => {
  test('the table is one stop of the Tab key', async ({ page }) => {
    await openView(page, ...SCHEDULE);
    const stop = table(page).locator('[data-cell][tabindex="0"]');
    await expect(stop).toHaveCount(1);
    const id = await rowId(page, 'Design the screens');
    const cell = cellOf(page, id, await columnId(page, 'Status'));
    await cell.focus();
    await expect(stop).toHaveCount(1);
    await expect(cell).toHaveAttribute('tabindex', '0');
  });

  test('arrows move from cell to cell, Enter edits, Escape leaves, Space ticks', async ({
    page,
  }) => {
    const opened = await openView(page, ...CUSTOMERS);
    const fields = await storedView(page, opened);
    const [first = '', second = ''] = await rowTitles(page);
    const [firstId, secondId] = [await rowId(page, first), await rowId(page, second)];
    const contact = await columnId(page, 'Contact name');
    const contactAt = fields.shownProperties.indexOf(contact) + 1;

    // From the heading of the title column, down to the first card and along its row.
    await header(page, 'Name').focus();
    await page.keyboard.press('ArrowDown');
    await expect(titleCell(page, firstId)).toBeFocused();
    for (let step = 0; step < contactAt; step += 1) await page.keyboard.press('ArrowRight');
    const cell = cellOf(page, firstId, contact);
    await expect(cell).toBeFocused();
    // The focused cell is in view, not under the title column.
    const clear = await cell.evaluate((element) => {
      const pinned = element
        .closest('[data-testid="table"]')
        ?.querySelector('[data-sticky="top"] [data-pinned]')
        ?.getBoundingClientRect();
      return element.getBoundingClientRect().left >= (pinned?.right ?? 0) - 1;
    });
    expect(clear).toBe(true);

    await page.keyboard.press('Enter');
    await expect(cell.locator('input')).toBeFocused();
    await page.keyboard.type(' (typed)');
    await page.keyboard.press('Escape');
    await expect(cell).toBeFocused();
    expect((await cell.textContent()) ?? '').not.toContain('(typed)');

    await page.keyboard.press('Enter');
    await page.keyboard.press(await primaryKey(page, 'a'));
    await page.keyboard.type('Keyboard Co.');
    await page.keyboard.press('Enter');
    await expect(cell).toHaveText('Keyboard Co.');
    await expect(cell).toBeFocused();

    // Down the column, and to the ends of the row.
    await page.keyboard.press('ArrowDown');
    await expect(cellOf(page, secondId, contact)).toBeFocused();
    const title = titleCell(page, secondId);
    await page.keyboard.press('Home');
    await expect(title).toBeFocused();
    // Enter on the title edits it.
    await page.keyboard.press('Enter');
    await expect(title.locator('input')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(title).toBeFocused();
    // The other platform's modifier cannot move the grid focus to its ends.
    const other = (await primaryName(page)) === 'Meta' ? 'Control' : 'Meta';
    for (const end of ['End', 'Home']) {
      await page.keyboard.press(`${other}+${end}`);
      await expect(title).toBeFocused();
    }
    // The column is remembered across the rows.
    await page.keyboard.press(await primaryKey(page, 'End'));
    await expect(table(page).locator('[data-row="calculations"] [data-cell]').last()).toBeFocused();
    await page.keyboard.press(await primaryKey(page, 'Home'));
    await expect(header(page, 'Name')).toBeFocused();
    // Enter on a heading opens its menu; Escape closes it and the focus is back.
    await page.keyboard.press('Enter');
    await expect(menuItem(page, 'sortAscending')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(menuItem(page, 'sortAscending')).toHaveCount(0);
    await expect(header(page, 'Name')).toBeFocused();
  });

  test('Space ticks a checkbox, and Enter on "+ New" makes a row', async ({ page }) => {
    await openView(page, 'Meeting notes', 'All meetings');
    const id = await rowId(page, 'Design review');
    const done = cellOf(page, id, await columnId(page, 'Decisions made'));
    const before = await done.getByRole('checkbox').isChecked();
    await done.focus();
    await page.keyboard.press('Space');
    await expect(done.getByRole('checkbox')).toBeChecked({ checked: !before });
    await expect(done).toBeFocused();

    const count = await cardRows(page).count();
    await table(page).locator('[data-kind="add"]').focus();
    await page.keyboard.press('Enter');
    await expect(cardRows(page)).toHaveCount(count + 1);
    await expect(cardRows(page).last().locator('input')).toBeFocused();
  });

  test('the buttons of a row are reached with Tab from its title', async ({ page }) => {
    await openView(page, ...SCHEDULE);
    const id = await rowId(page, 'Design the screens');
    const open = rowOf(page, id).locator('a[data-open-card]');
    const more = rowOf(page, id).locator('[data-more]');
    await titleCell(page, id).focus();
    if (test.info().project.name === 'desktop') {
      await page.keyboard.press(await tabKey(page));
      await expect(open).toBeFocused();
      // Focus shows what hover shows.
      await expect(open.locator('xpath=..')).toHaveCSS('opacity', '1');
    }
    await page.keyboard.press(await tabKey(page));
    await expect(more).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(menuItem(page, 'delete')).toBeVisible();
    await page.keyboard.press('Escape');
    // Escape on a button of the cell goes back to the cell.
    await expect(more).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(titleCell(page, id)).toBeFocused();
  });
});

test.describe('screenshots', () => {
  test.skip(!process.env.FVOCI_SCREENS, 'set FVOCI_SCREENS=1 to take the screenshots');

  for (const scheme of ['light', 'dark'] as const) {
    test(`the table, ${scheme}`, async ({ page }) => {
      const shoot = await camera(page, 'table', scheme);
      await openView(page, ...SCHEDULE);
      await shoot('table');

      // Scrolled sideways: the title column stays and casts its shadow.
      await scrollTo(table(page), 120, 0);
      await expect(table(page)).toHaveAttribute('data-scrolled', '');
      await shoot('table-scrolled');

      // A cell being edited: the options of a select.
      await scrollTo(table(page), 0, 0);
      const id = await rowId(page, 'Design the screens');
      await press(cellOf(page, id, await columnId(page, 'Phase')));
      await expect(page.locator('[data-presentation]')).toBeVisible();
      await shoot('table-select');
      await page.keyboard.press('Escape');

      await openHeaderMenu(page, 'Status');
      await shoot('table-column-menu');
      await page.keyboard.press('Escape');

      await openView(page, ...ISSUES);
      await shoot('table-grouped');
      await openView(page, 'Study notes', 'Still to review');
      await shoot('table-read-only');
    });
  }
});

test.describe('five hundred rows', () => {
  test.skip(!process.env.FVOCI_MEASURE, 'set FVOCI_MEASURE=1 to measure');
  // Run it with `--trace off --workers 1`: recording a trace takes a snapshot of the page at
  // every step, and that would be what is measured.

  test('how long the first drawing takes, and how scrolling goes', async ({ page }) => {
    test.setTimeout(120_000);
    await page.goto('/');
    await expect(page.getByTestId('app-shell')).toBeVisible();
    // The cards are made while another board is shown; then the table is opened on all of them at once.
    const target = await page.evaluate(async () => {
      const { backend } = (window as unknown as { fvociDev: Dev }).fvociDev;
      const [workspace] = await backend.workspaces();
      const boards = await backend.boards(workspace?.id ?? '');
      const board = boards.find((each) => each.title === 'Customer contacts');
      const other = boards.find((each) => each.title === 'Meeting notes');
      if (!board || !other) throw new Error('the seed has no such boards');
      const view = (await backend.views(board.id)).find((each) => each.title === 'All customers');
      const start = (await backend.views(other.id)).find((each) => each.title === 'All meetings');
      if (!view || !start) throw new Error('the seed has no such views');
      backend.latency = 0;
      for (let at = 0; at < 495; at += 1) {
        await backend.createCard(board.id, { title: `Contact ${String(at + 1).padStart(3, '0')}` });
      }
      return { board: board.id, view: view.id, other: other.id, start: start.id };
    });
    const go = (path: string): Promise<void> =>
      page.evaluate((to) => {
        history.pushState(null, '', to);
        window.dispatchEvent(new PopStateEvent('popstate'));
      }, path);
    await go(boardPath(target.other, target.start));
    await expect(cardRows(page)).toHaveCount(4);

    const firstDraw = await page.evaluate(
      async (to) => {
        const started = performance.now();
        history.pushState(null, '', to);
        window.dispatchEvent(new PopStateEvent('popstate'));
        // The table draws a window of its rows (table-window.ts): it is drawn once it counts them all.
        const counted = (): number =>
          Number(document.querySelector('[data-testid="table"]')?.getAttribute('aria-rowcount'));
        while (!(counted() >= 503)) await new Promise((resolve) => setTimeout(resolve, 0));
        const drawn = performance.now();
        // Two frames: the rows are laid out and painted.
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        return { toRows: drawn - started, toPaint: performance.now() - started };
      },
      boardPath(target.board, target.view),
    );
    // The headings, 500 rows, the row that adds one and the totals.
    await expect(table(page)).toHaveAttribute('aria-rowcount', '503');

    const nodes = await table(page).evaluate((element) => element.querySelectorAll('*').length);
    const scroll = await table(page).evaluate(async (element) => {
      const frames: number[] = [];
      let last = performance.now();
      for (let at = 0; at < 120; at += 1) {
        element.scrollTop += 60;
        element.scrollLeft = (at % 40) * 10;
        await new Promise((resolve) => requestAnimationFrame(resolve));
        const now = performance.now();
        frames.push(now - last);
        last = now;
      }
      frames.sort((a, b) => a - b);
      return {
        median: frames[Math.floor(frames.length / 2)],
        p95: frames[Math.floor(frames.length * 0.95)],
        worst: frames.at(-1),
      };
    });
    // One cell edited among five hundred rows: one of those drawn, half way down them.
    const edit = await page.evaluate(async () => {
      const cells = document.querySelectorAll<HTMLElement>(
        '[data-testid="table"] [data-nav-row][data-card] [data-kind="value"]',
      );
      const cell = cells[Math.floor(cells.length / 2)];
      const started = performance.now();
      cell?.click();
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return performance.now() - started;
    });
    const round = (value: number | undefined): number => Math.round((value ?? 0) * 10) / 10;
    // A figure for the report, not a check: printed where the test runner shows it.
    console.warn(
      `[${test.info().project.name}] 500 rows × 13 columns: ${nodes} elements; ` +
        `first drawing ${round(firstDraw.toRows)} ms to the rows, ${round(firstDraw.toPaint)} ms to the second frame after; ` +
        `scrolling 120 frames: median ${round(scroll.median)} ms, 95th ${round(scroll.p95)} ms, worst ${round(scroll.worst)} ms; ` +
        `pressing a cell: ${round(edit)} ms to the second frame after`,
    );
  });
});
