/**
 * What the browser tests of the table view share: opening one, its rows, cells, columns and
 * groups by what they are called, and what the in-memory backend stored of them.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { BoardViewFields, Card } from '../src/lib/logic/wire.ts';

import { placeOf, type Place } from './address.ts';
import { openView as openBoardView, type Point } from './kanban.support.ts';
import { primaryKey } from './keyboard.support.ts';
import { dev, pressAtRest } from './shell.support.ts';

export const TITLE = '__title';

/** The seeded views these tests open: a board and a view of it, by their titles. */
export const SCHEDULE = ['Project schedule', 'Task table'] as const;
export const CUSTOMERS = ['Customer contacts', 'All customers'] as const;
export const ISSUES = ['Issue tracker', 'All issues'] as const;

export const table = (page: Page): Locator => page.getByTestId('table');
export const cardRows = (page: Page): Locator =>
  table(page).locator('[data-nav-row]:has([data-kind="title"])');
export const header = (page: Page, name: string): Locator =>
  table(page).getByRole('columnheader', { name, exact: true });
export const rowOf = (page: Page, rowId: string): Locator =>
  table(page).locator(`[data-nav-row][data-row="${rowId}"]`);
export const titleCell = (page: Page, rowId: string): Locator =>
  rowOf(page, rowId).locator('[data-kind="title"]');
export const cellOf = (page: Page, rowId: string, columnId: string): Locator =>
  rowOf(page, rowId).locator(`[data-cell][data-col="${columnId}"]`);
/** A menu or a picker, whichever way it opened: a dropdown, a popover, or a sheet. */
export const surface = (page: Page): Locator =>
  page.locator('[data-testid="dropdown"], [data-testid="bottom-sheet"], [data-presentation]');
export const menuItem = (page: Page, action: string): Locator =>
  page.locator(`[data-action="${action}"]`);

/** The cell of the summary row under a column. */
export const calculation = (page: Page, column: string): Locator =>
  table(page).locator(`[data-kind="calculation"][data-col="${column}"]`);

/** Opens a view of a seeded board by the titles of both, and gives its place. */
export async function openView(page: Page, board: string, view: string): Promise<Place> {
  await openBoardView(page, test.info(), board, view);
  await expect(table(page)).toBeVisible();
  return placeOf(page.url());
}

/** Changes the view as the backend, without the screen: for setting a scene. */
export async function patchView(
  page: Page,
  opened: Place,
  updatedFields: Partial<BoardViewFields>,
): Promise<void> {
  await (
    await dev(page)
  ).evaluate(
    async ({ backend }, { boardId, viewId, patch }) => {
      await backend.patchView(boardId, viewId, patch);
    },
    { ...opened, patch: { updatedFields } },
  );
}

/** Opens a table view with its sort cleared, so rows stand in manual order and can be dragged. */
export async function openUnsortedView(
  page: Page,
  ...titles: readonly [string, string]
): Promise<Place> {
  const opened = await openView(page, ...titles);
  await patchView(page, opened, { sort: [] });
  await keeps(page, opened, { sort: [] });
  return opened;
}

/** The view as the backend has it now. */
export async function storedView(page: Page, opened: Place): Promise<BoardViewFields> {
  return (await dev(page)).evaluate(async ({ backend }, { boardId, viewId }) => {
    const view = (await backend.views(boardId)).find((each) => each.id === viewId);
    if (!view) throw new Error('the view is gone');
    return view.fields;
  }, opened);
}

/** Waits until the stored view has these fields. */
export const keeps = (page: Page, opened: Place, fields: Partial<BoardViewFields>): Promise<void> =>
  expect.poll(() => storedView(page, opened)).toMatchObject(fields);

/** The cards of the board that are no templates. */
export async function storedCards(page: Page, { boardId }: Place): Promise<Card[]> {
  const cards = await (
    await dev(page)
  ).evaluate(({ backend }, board) => backend.cards(board), boardId);
  return cards.filter((card) => !card.fields.isTemplate);
}

/** A stored card, by its identifier or its title. */
export const storedCard = async (
  page: Page,
  opened: Place,
  named: string,
): Promise<Card | undefined> =>
  (await storedCards(page, opened)).find((card) => card.id === named || card.title === named);

/** Those cards in the board's manual order (by place, then id). */
export async function storedOrder(page: Page, opened: Place): Promise<string[]> {
  const places = (await storedCards(page, opened)).map(({ id, fields }) => [
    fields.order ?? '',
    id,
  ]);
  // By their code units, as the board sorts them.
  const before = ([a = '', one = '']: string[], [b = '', other = '']: string[]): boolean =>
    a === b ? one < other : a < b;
  return places.sort((a, b) => (before(a, b) ? -1 : 1)).map(([, id]) => id ?? '');
}

/** Adds cards as somebody else would: they arrive as changes of the board. */
export async function addCards(page: Page, { boardId }: Place, wanted: number): Promise<void> {
  await (
    await dev(page)
  ).evaluate(
    async ({ backend }, { board, count }) => {
      const { latency } = backend;
      backend.latency = 0;
      for (let at = 1; at <= count; at += 1) {
        await backend.createCard(board, { title: `Extra ${String(at).padStart(3, '0')}` });
      }
      backend.latency = latency;
    },
    { board: boardId, count: wanted },
  );
}

/** What the columns of a row, or of the headings, are, from left to right. */
export const columnsOf = (cells: Locator): Promise<(string | null)[]> =>
  cells.evaluateAll((all) => all.map((cell) => cell.getAttribute('data-col')));
/** How wide a heading is. */
export const widthOf = (page: Page, name: string): Promise<number> =>
  header(page, name).evaluate((cell) => cell.getBoundingClientRect().width);
/** The width of the pinned column of the title. */
export const pinnedWidth = (page: Page): Promise<number | undefined> =>
  table(page).evaluate(
    (element) =>
      element.querySelector('[data-sticky="top"] [data-pinned]')?.getBoundingClientRect().width,
  );
/** How far the table can be scrolled each way. */
export const roomOf = (page: Page): Promise<Point> =>
  table(page).evaluate((element) => ({
    x: element.scrollWidth - element.clientWidth,
    y: element.scrollHeight - element.clientHeight,
  }));
/** A list whose first is moved between the third and the fourth. */
export const firstMoved = <T>(all: T[]): T[] => [
  ...all.slice(1, 3),
  ...all.slice(0, 1),
  ...all.slice(3),
];

export interface Group {
  heading: Locator;
  optionId: string;
  /** The title cells of its rows. */
  titles: Locator;
}
/** The rows of a group, by the option they have. */
export const listOf = (page: Page, optionId: string): Locator =>
  table(page).locator(`[data-list="group:${optionId}"]`);
/** A group of the table, by its place. */
export async function groupAt(page: Page, at: number): Promise<Group> {
  const heading = table(page).locator('[data-group-header]').nth(at);
  const optionId = ((await heading.getAttribute('data-row')) ?? '').replace('group:', '');
  return { heading, optionId, titles: listOf(page, optionId).locator('[data-kind="title"]') };
}

export async function columnId(page: Page, name: string): Promise<string> {
  const id = await header(page, name).getAttribute('data-col');
  expect(id, `column "${name}"`).not.toBeNull();
  return id ?? '';
}

/** The titles of the rows, from top to bottom. */
export async function rowTitles(page: Page): Promise<string[]> {
  const cells = table(page).locator('[data-kind="title"]');
  return cells.evaluateAll((all) =>
    all.map((cell) => {
      const title = cell.querySelector('[data-slot="row-title"]')?.textContent;
      return title ?? cell.querySelector('input')?.value ?? '';
    }),
  );
}

export async function rowId(page: Page, title: string): Promise<string> {
  const id = await table(page)
    .locator('[data-slot="row-title"]')
    .evaluateAll((titles, wanted) => {
      const found = titles.find((each) => each.textContent === wanted);
      return found?.closest('[data-row]')?.getAttribute('data-row') ?? '';
    }, title);
  expect(id, `row "${title}"`).not.toBe('');
  return id;
}

/** Scrolls a cell out from under the pinned row and column, as a person would before pressing it. */
export async function reveal(cell: Locator): Promise<void> {
  await cell.evaluate((element) => {
    const root = element.closest<HTMLElement>('[data-testid="table"]');
    if (!root) return;
    const box = (selector: string): DOMRect | undefined =>
      root.querySelector(selector)?.getBoundingClientRect();
    const pinned = box('[data-sticky="top"] [data-pinned]');
    if (pinned && !element.hasAttribute('data-pinned')) {
      root.scrollLeft += element.getBoundingClientRect().left - pinned.right;
    }
    const top = box('[data-sticky="top"]');
    const bottom = box('[data-sticky="bottom"]');
    const rect = element.getBoundingClientRect();
    if (top && rect.top < top.bottom) root.scrollTop -= top.bottom - rect.top;
    else if (bottom && rect.bottom > bottom.top) root.scrollTop += rect.bottom - bottom.top;
  });
}

/** Presses a cell near its top left corner: the part that is in view even in a narrow pane. */
export async function press(cell: Locator): Promise<void> {
  const page = cell.page();
  // A menu or a picker on its way out still covers the page, and keeps it from being pressed.
  await expect(surface(page)).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => getComputedStyle(document.body).pointerEvents))
    .not.toBe('none');
  await reveal(cell);
  // At the point itself: a click on the locator would first scroll the cell to where it likes,
  // which in a narrow pane can be under the title column.
  const corner = await cell.evaluate((element) => {
    const rect = element.getBoundingClientRect();
    return { x: rect.x, y: rect.y };
  });
  await page.mouse.click(corner.x + 10, corner.y + 12);
}

/** Opens the menu of a column's heading, and chooses a line of it. */
export async function openHeaderMenu(page: Page, name: string, action?: string): Promise<void> {
  await press(header(page, name));
  await expect(surface(page).first()).toBeVisible();
  if (action !== undefined) await pressAtRest(menuItem(page, action));
}

/** Opens the "more" menu of a row, and chooses a line of it. Where the device hovers, the button shows on hover. */
export async function openRowMenu(page: Page, id: string, action?: string): Promise<void> {
  await titleCell(page, id).hover();
  await rowOf(page, id).locator('[data-more]').click();
  await expect(surface(page).first()).toBeVisible();
  if (action !== undefined) await pressAtRest(menuItem(page, action));
}

/** Ctrl+Z with the focus on a cell of the table. The undo itself waits for the change it takes back. */
export async function undo(page: Page): Promise<void> {
  await table(page).locator('[data-cell][tabindex="0"]').first().focus();
  await page.keyboard.press(await primaryKey(page, 'z'));
}

/** Waits until the table is scrolled to a place. */
export async function scrolledTo(
  page: Page,
  place: { x: number; y?: number },
  message?: string,
): Promise<void> {
  const now = (): Promise<Point> =>
    table(page).evaluate((element) => ({ x: element.scrollLeft, y: element.scrollTop }));
  await expect.poll(now, { message }).toMatchObject(place);
}

export async function centre(locator: Locator): Promise<{ x: number; y: number; box: DOMRect }> {
  const box = await locator.evaluate(
    (element) => element.getBoundingClientRect().toJSON() as DOMRect,
  );
  return { x: box.x + box.width / 2, y: box.y + box.height / 2, box };
}
