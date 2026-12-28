/**
 * The columns of a table made wider, sorted by, hidden and moved, and its rows
 * moved: by the menus, the mouse, a finger and the keys. A mouse is needed to
 * drag with, and only the project `desktop` has one; a finger, the others.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { Finger, type Point } from './kanban.support.ts';
import {
  type Group,
  ISSUES,
  SCHEDULE,
  TITLE,
  cardRows,
  cellOf,
  centre,
  columnId,
  columnsOf,
  firstMoved,
  groupAt,
  header,
  keeps,
  listOf,
  menuItem,
  openHeaderMenu,
  openUnsortedView,
  openView,
  rowId,
  rowOf,
  rowTitles,
  storedCard,
  storedOrder,
  storedView,
  surface,
  table,
  titleCell,
  undo,
  widthOf,
} from './table.support.ts';

/** Picks something up with the mouse and brings it somewhere: off its place first, so that it is a drag. */
async function carry(page: Page, from: Point, off: Point, to: Point): Promise<void> {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + off.x, from.y + off.y, { steps: 2 });
  await page.mouse.move(to.x, to.y, { steps: 10 });
}

/** The rows of a table in manual order: their titles, their cards, and where the first is carried. */
async function rowsToMove(page: Page): Promise<{
  titles: string[];
  ids: string[];
  first: string;
  fourth: string;
  from: Awaited<ReturnType<typeof centre>>;
  /** Past the middle of the third row: it would land above the fourth. */
  to: Point;
}> {
  const titles = await rowTitles(page);
  const ids = await Promise.all(titles.map((title) => rowId(page, title)));
  const [first, , third, fourth] = ids;
  if (!first || !third || !fourth) throw new Error('the board has fewer rows than expected');
  const { x, y, box } = await centre(titleCell(page, third));
  const from = await centre(titleCell(page, first));
  return { titles, ids, first, fourth, from, to: { x, y: y + box.height / 2 - 3 } };
}

test.describe('columns', () => {
  test('the menu of a heading makes the column wider and narrower, and the view keeps it', async ({
    page,
  }) => {
    const opened = await openView(page, ...SCHEDULE);
    const status = await columnId(page, 'Status');
    const width = (): Promise<number> => widthOf(page, 'Status');
    expect(await width()).toBe(150);

    await openHeaderMenu(page, 'Status', 'wider');
    await expect.poll(width).toBe(198);
    await keeps(page, opened, { columnWidths: { [status]: 198 } });

    for (const _ of [1, 2, 3]) await openHeaderMenu(page, 'Status', 'narrower');
    // Never narrower than the least width.
    await expect.poll(width).toBe(100);
    await keeps(page, opened, { columnWidths: { [status]: 100 } });
    // Every row follows.
    const { box } = await centre(cellOf(page, await rowId(page, 'Agree on the scope'), status));
    expect(box.width).toBe(100);

    await undo(page);
    await expect.poll(width).toBe(102);
  });

  test('the handle at the edge of a heading is moved with the arrow keys', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    const status = await columnId(page, 'Status');
    const handle = table(page).locator(`[data-resize="${status}"]`);
    await expect(handle).toHaveAttribute('role', 'separator');
    await expect(handle).toHaveAttribute('aria-valuenow', '150');
    await handle.focus();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(handle).toHaveAttribute('aria-valuenow', '182');
    await page.keyboard.press('ArrowLeft');
    await expect(handle).toHaveAttribute('aria-valuenow', '166');
    await keeps(page, opened, { columnWidths: { [status]: 166 } });
    // The arrows were the handle's: the focus did not move to another cell.
    await expect(handle).toBeFocused();
  });

  test('the handle is dragged with the mouse; the width is stored once, when it is let go', async ({
    page,
  }) => {
    test.skip(test.info().project.name !== 'desktop', 'dragging the handle needs a mouse');
    const opened = await openView(page, ...SCHEDULE);
    const status = await columnId(page, 'Status');
    const grip = await centre(table(page).locator(`[data-resize="${status}"]`));
    const width = (): Promise<number> => widthOf(page, 'Status');

    await carry(page, grip, { x: 30, y: 0 }, { x: grip.x + 60, y: grip.y });
    // The table follows while it is dragged, and nothing is stored yet.
    await expect.poll(width).toBe(210);
    await expect
      .poll(async () => (await storedView(page, opened)).columnWidths[status])
      .toBeUndefined();
    await page.mouse.up();
    await keeps(page, opened, { columnWidths: { [status]: 210 } });
    await expect.poll(width).toBe(210);
    // Letting go of the handle did not open the menu of the heading.
    await expect(surface(page)).toHaveCount(0);

    // One change, one undo.
    await undo(page);
    await expect.poll(width).toBe(150);
  });

  test('the width of the title column changes from its menu too', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    const shown = async (): Promise<number> => Math.round(await widthOf(page, 'Name'));
    const before = await shown();
    await openHeaderMenu(page, 'Name', 'narrower');
    // From the width it shows (half of the pane where that is less than the default),
    // and what it shows is again never more than half of the pane.
    const half = await table(page).evaluate((element) => element.clientWidth / 2);
    const narrower = Math.max(100, before - 48);
    await expect.poll(shown).toBe(Math.round(Math.min(narrower, half)));
    await keeps(page, opened, { columnWidths: { [TITLE]: narrower } });
  });

  test('the menu of a heading moves the column a step, and hides it', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    const [first, second, ...rest] = (await storedView(page, opened)).shownProperties;
    const status = await columnId(page, 'Status');
    expect(first).toBe(status);

    await openHeaderMenu(page, 'Status');
    await expect(menuItem(page, 'moveLeft')).toBeDisabled();
    await menuItem(page, 'moveRight').click();
    await keeps(page, opened, { shownProperties: [second ?? '', status, ...rest] });
    const shown = await columnsOf(table(page).locator('[data-kind="header"]'));
    expect(shown).toEqual([TITLE, second, status, ...rest]);
    // The cells of every row moved with the heading.
    const row = rowOf(page, await rowId(page, 'Agree on the scope'));
    expect(await columnsOf(row.locator('[data-cell]'))).toEqual(shown);

    await openHeaderMenu(page, 'Status', 'hide');
    await expect(header(page, 'Status')).toHaveCount(0);
    await keeps(page, opened, { shownProperties: [second ?? '', ...rest] });

    await undo(page);
    await expect(header(page, 'Status')).toHaveCount(1);
  });

  test('a heading is dragged to another place with the mouse', async ({ page }) => {
    test.skip(test.info().project.name !== 'desktop', 'dragging a heading needs a mouse');
    const opened = await openView(page, ...SCHEDULE);
    const before = (await storedView(page, opened)).shownProperties;
    const from = await centre(header(page, 'Status'));
    const to = await centre(header(page, 'Owner'));

    await carry(page, from, { x: 8, y: 0 }, { x: to.x + 20, y: to.y });
    await expect(table(page)).toHaveAttribute('data-dragging', 'pointer');
    // A line shows where it would land: between "Owner" and "Period".
    await expect(header(page, 'Period')).toHaveAttribute('data-drop', 'before');
    await expect(page.locator('[data-drag-overlay]')).toBeVisible();
    await page.mouse.up();
    await keeps(page, opened, { shownProperties: firstMoved(before) });
    // The drag was not a click: the menu of the heading did not open.
    await expect(surface(page)).toHaveCount(0);
  });

  test('a heading is moved with the keyboard: Space, arrows, Space', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    const before = (await storedView(page, opened)).shownProperties;
    const announcer = page.getByTestId('table-column-announcer');
    await header(page, 'Status').focus();
    await page.keyboard.press('Space');
    await expect(table(page)).toHaveAttribute('data-dragging', 'keyboard');
    await expect(announcer).toContainText('Picked up the Status column');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(announcer).toContainText('column 3 of 7');
    await page.keyboard.press('Space');
    await expect(table(page)).not.toHaveAttribute('data-dragging');
    await keeps(page, opened, { shownProperties: firstMoved(before) });
    await expect(header(page, 'Status')).toBeFocused();

    // Escape puts a carried column back.
    for (const key of ['Space', 'ArrowLeft', 'Escape']) await page.keyboard.press(key);
    await expect(table(page)).not.toHaveAttribute('data-dragging');
    await expect
      .poll(async () => (await storedView(page, opened)).shownProperties)
      .toEqual(firstMoved(before));
  });

  test('the menu of a heading sorts the view by its column', async ({ page }) => {
    const opened = await openView(page, ...SCHEDULE);
    await openHeaderMenu(page, 'Name', 'sortDescending');
    await expect(header(page, 'Name')).toHaveAttribute('aria-sort', 'descending');
    await expect
      .poll(async () => (await storedView(page, opened)).sort)
      .toEqual([{ propertyId: TITLE, reversed: true }]);
    const descending = await rowTitles(page);
    expect(descending).toEqual([...descending].sort((a, b) => b.localeCompare(a, 'en')));

    await openHeaderMenu(page, 'Name', 'sortAscending');
    await expect(header(page, 'Name')).toHaveAttribute('aria-sort', 'ascending');
    await expect.poll(() => rowTitles(page)).toEqual([...descending].reverse());
  });
});

test.describe('moving rows', () => {
  test('a row is dragged by its title with the mouse, to the place the line shows', async ({
    page,
  }) => {
    test.skip(test.info().project.name !== 'desktop', 'dragging a row needs a mouse');
    const opened = await openUnsortedView(page, ...SCHEDULE);
    const { titles, ids, fourth, from, to } = await rowsToMove(page);
    await carry(page, from, { x: 2, y: 8 }, to);
    await expect(table(page)).toHaveAttribute('data-dragging', 'pointer');
    await expect(rowOf(page, fourth)).toHaveAttribute('data-drop-before', '');
    await expect(page.locator('[data-drag-overlay]')).toBeVisible();
    await page.mouse.up();

    await expect.poll(() => rowTitles(page)).toEqual(firstMoved(titles));
    await expect.poll(() => storedOrder(page, opened)).toEqual(firstMoved(ids));
    // The drag was not a click: the title is not being edited.
    await expect(table(page).locator('input')).toHaveCount(0);

    await undo(page);
    await expect.poll(() => rowTitles(page)).toEqual(titles);
  });

  test('a finger that rests on the title picks the row up; moving it carries the row', async ({
    page,
  }) => {
    test.skip(test.info().project.name === 'desktop', 'a finger: the projects with a touch screen');
    const opened = await openUnsortedView(page, ...SCHEDULE);
    const { titles, first, fourth, from, to } = await rowsToMove(page);

    const finger = await Finger.on(page);
    const start = { x: from.box.x + 14, y: from.y };
    // When the finger lands and when the table says the row is picked up, by
    // the page's own clock: a busy machine runs the test's steps late, the
    // page's timers never early.
    await table(page).evaluate((element) => {
      const times: { landed?: number; picked?: number } = {};
      Reflect.set(window, 'restTimes', times);
      // When the page handles the press, as the rest starts: not when the touch was made.
      const landed = (): void => {
        times.landed ??= performance.now();
      };
      document.addEventListener('pointerdown', landed, { capture: true });
      new MutationObserver(() => {
        if (element.hasAttribute('data-dragging')) times.picked ??= performance.now();
      }).observe(element, { attributes: true, attributeFilter: ['data-dragging'] });
    });
    await finger.down(start);
    await expect(table(page)).toHaveAttribute('data-dragging', 'pointer');
    // Not at once: a finger that has only just landed may still be about to
    // scroll. It rests 300ms (drag/settings.ts `touchDelay`) first.
    const rest = await page.evaluate(() => {
      const times = Reflect.get(window, 'restTimes') as { landed?: number; picked?: number };
      return (times.picked ?? 0) - (times.landed ?? Infinity);
    });
    expect(rest).toBeGreaterThanOrEqual(295);
    await finger.move({ x: start.x, y: to.y });
    await expect(rowOf(page, fourth)).toHaveAttribute('data-drop-before', '');
    await finger.up();

    await expect.poll(() => rowTitles(page)).toEqual(firstMoved(titles));
    await expect.poll(async () => (await storedOrder(page, opened))[2]).toBe(first);
    // The long press was not a tap: the title is not being edited.
    await expect(table(page).locator('input')).toHaveCount(0);
  });

  test('a row let go outside the table goes back', async ({ page }) => {
    test.skip(test.info().project.name !== 'desktop', 'dragging a row needs a mouse');
    await openUnsortedView(page, ...SCHEDULE);
    const { titles, from } = await rowsToMove(page);
    const { box } = await centre(table(page));
    await carry(page, from, { x: 2, y: 8 }, { x: from.x, y: box.y - 20 });
    await expect(page.getByTestId('table-notice')).toHaveText('Let go to cancel.');
    await page.mouse.up();
    await expect(table(page)).not.toHaveAttribute('data-dragging');
    expect(await rowTitles(page)).toEqual(titles);
  });

  test('a row is moved with the keyboard: Space on its title, arrows, Space', async ({ page }) => {
    const opened = await openUnsortedView(page, ...SCHEDULE);
    const { titles, first } = await rowsToMove(page);
    const announcer = page.getByTestId('table-row-announcer');

    await titleCell(page, first).focus();
    await page.keyboard.press('Space');
    await expect(table(page)).toHaveAttribute('data-dragging', 'keyboard');
    await expect(announcer).toContainText(`Picked up ${titles[0]}`);
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await expect(announcer).toContainText('row 3 of 6');
    // The row stands where it would land while it is carried.
    expect(await rowTitles(page)).toEqual(firstMoved(titles));
    await page.keyboard.press('Space');

    await expect(table(page)).not.toHaveAttribute('data-dragging');
    await expect.poll(() => rowTitles(page)).toEqual(firstMoved(titles));
    await expect.poll(async () => (await storedOrder(page, opened))[2]).toBe(first);
    await expect(titleCell(page, first)).toBeFocused();

    for (const key of ['Space', 'ArrowUp', 'Escape']) await page.keyboard.press(key);
    expect(await rowTitles(page)).toEqual(firstMoved(titles));
  });

  test('a row carried into another group takes the value of that group', async ({ page }) => {
    const opened = await openUnsortedView(page, ...ISSUES);
    const { groupBy = '' } = await storedView(page, opened);
    const [from, to] = [await groupAt(page, 0), await groupAt(page, 1)];
    const moved = from.titles.first();
    const id = (await moved.locator('xpath=..').getAttribute('data-row')) ?? '';
    const rowIn = (group: Group): Locator =>
      listOf(page, group.optionId).locator(`[data-row="${id}"]`);

    await moved.focus();
    // Left and right go from group to group.
    for (const key of ['Space', 'ArrowRight', 'Space']) await page.keyboard.press(key);
    await expect(rowIn(to)).toHaveCount(1);
    await expect
      .poll(async () => (await storedCard(page, opened, id))?.fields.properties[groupBy])
      .toBe(to.optionId);
    // The value and the place are one step back.
    await undo(page);
    await expect(rowIn(from)).toHaveCount(1);
  });

  test('in a sorted view rows are not moved by hand', async ({ page }) => {
    await openView(page, ...SCHEDULE);
    await expect(cardRows(page)).not.toHaveCount(0);
    await expect(table(page).locator('[data-nav-row][data-drag-item]')).toHaveCount(0);
    await cardRows(page).first().locator('[data-kind="title"]').focus();
    await page.keyboard.press('Space');
    await expect(table(page)).not.toHaveAttribute('data-dragging');
  });
});
