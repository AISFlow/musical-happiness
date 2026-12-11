/**
 * The sidebar, end to end, on the in-memory backend: its three shapes and
 * what happens between them, the drawer and the back button, and its
 * categories. Its boards are in `sidebar-boards.spec.ts`.
 *
 * Every test runs at the three stages (the three projects) unless it says
 * that it is about one of them.
 */
import { expect, test } from '@playwright/test';

import { ON_A_VIEW } from './address.ts';
import {
  boardLink,
  boardMenu,
  boardsIn,
  categories,
  category,
  categoryMenu,
  categoryToggle,
  chooseFromMenu,
  FIRST_BOARD,
  hideSidebar,
  openApp,
  pane,
  scrim,
  shell,
  showSidebar,
  sidebar,
  stageOf,
  strip,
  topBar,
} from './shell.support.ts';

test.describe('the shapes of the sidebar', () => {
  test('the list of boards is where the stage puts it', async ({ page }) => {
    await openApp(page);
    const stage = await stageOf(page);
    const board = await pane(page).boundingBox();

    if (stage === 'expanded') {
      await expect(shell(page)).toHaveAttribute('data-sidebar', 'fixed');
      await expect(sidebar(page)).toBeVisible();
      await expect(strip(page)).toBeHidden();
      await expect(page.getByTestId('open-sidebar')).toHaveCount(0);
      expect((await sidebar(page).boundingBox())?.width).toBe(256);
      expect(board?.x).toBe(256);
    } else if (stage === 'medium') {
      await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
      await expect(sidebar(page)).toBeHidden();
      await expect(strip(page)).toBeVisible();
      await expect(page.getByTestId('open-sidebar')).toHaveCount(0);
      expect((await strip(page).boundingBox())?.width).toBe(56);
      expect(board?.x).toBe(56);
      // One button a board, and the board on the page is marked.
      await expect(strip(page).getByRole('link')).toHaveCount(8);
      await expect(strip(page).getByRole('link', { name: FIRST_BOARD })).toHaveAttribute(
        'aria-current',
        'page',
      );
    } else {
      await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
      await expect(sidebar(page)).toBeHidden();
      await expect(strip(page)).toBeHidden();
      await expect(page.getByTestId('open-sidebar')).toBeVisible();
      expect(board?.x).toBe(0);
    }
  });

  test('the drawer lies over the page, takes the focus, and closes in every way it should', async ({
    page,
  }) => {
    await openApp(page);
    const stage = await stageOf(page);
    test.skip(stage === 'expanded', 'an expanded page has no drawer');
    const opener = page.getByTestId(stage === 'compact' ? 'open-sidebar' : 'expand-sidebar');
    const before = await pane(page).boundingBox();
    const width = page.viewportSize()?.width ?? 0;

    await opener.click();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'drawer');
    await expect(sidebar(page)).toHaveRole('dialog');
    await expect(sidebar(page)).toBeFocused();
    await expect(scrim(page)).toBeVisible();
    // Over the page: the board has not moved. Three quarters of the screen, 288px at most.
    expect(await pane(page).boundingBox()).toEqual(before);
    await expect
      .poll(async () => (await sidebar(page).boundingBox())?.x, { message: 'slid in' })
      .toBe(0);
    expect((await sidebar(page).boundingBox())?.width).toBe(Math.min(288, width * 0.75));
    // What is behind it cannot be reached.
    await expect(pane(page)).toHaveAttribute('inert');

    // A tap outside.
    await page.mouse.click(width - 20, 300);
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await expect(sidebar(page)).toBeHidden();
    await expect(pane(page)).not.toHaveAttribute('inert');
    await expect(opener).toBeFocused();

    // Escape.
    await opener.click();
    await expect(sidebar(page)).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');

    // Its own button.
    await opener.click();
    await sidebar(page).getByRole('button', { name: 'Close sidebar' }).click();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
  });

  test('the drawer still takes and returns the focus while a stylesheet is loading', async ({
    page,
  }) => {
    await openApp(page);
    const stage = await stageOf(page);
    test.skip(stage === 'expanded', 'an expanded page has no drawer');
    const opener = page.getByTestId(stage === 'compact' ? 'open-sidebar' : 'expand-sidebar');
    let release: (() => void) | undefined;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    let requested = false;
    await page.route('**/fvoci-pending-sheet.css', async (route) => {
      requested = true;
      await held;
      await route.fulfill({ contentType: 'text/css', body: '' }).catch(() => undefined);
    });
    try {
      await page.evaluate(() => {
        const link = document.createElement('link');
        link.rel = 'stylesheet';
        link.href = '/fvoci-pending-sheet.css';
        document.head.append(link);
      });
      await expect.poll(() => requested).toBe(true);

      await opener.click();
      await expect(shell(page)).toHaveAttribute('data-sidebar', 'drawer');
      await expect(sidebar(page)).toBeFocused();

      await page.keyboard.press('Escape');
      await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
      await expect(opener).toBeFocused();
    } finally {
      release?.();
      await page.unroute('**/fvoci-pending-sheet.css').catch(() => undefined);
    }
  });

  test('the back button closes the drawer and leaves the address alone', async ({ page }) => {
    await openApp(page);
    test.skip((await stageOf(page)) === 'expanded', 'an expanded page has no drawer');
    const address = page.url();

    await showSidebar(page);
    await page.goBack();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    expect(page.url()).toBe(address);
    await expect(page.getByTestId('board-page')).toBeVisible();

    // Closed some other way, the drawer takes its step of the history back:
    // the next "back" is not swallowed by a drawer that is no longer there.
    await showSidebar(page);
    await hideSidebar(page);
    await showSidebar(page);
    await page.goBack();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    expect(page.url()).toBe(address);
  });

  test('a board chosen in the drawer: the drawer closes, and "back" returns to the board before', async ({
    page,
  }) => {
    await openApp(page);
    test.skip((await stageOf(page)) === 'expanded', 'an expanded page has no drawer');
    const first = page.url();

    await showSidebar(page);
    await boardLink(page, 'Issue tracker').click();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Issue tracker');
    await expect(page).not.toHaveURL(first);
    await expect(page).toHaveURL(ON_A_VIEW);
    const second = page.url();

    // The new address took the place of the drawer's step: one "back" is the board before.
    await page.goBack();
    await expect(page).toHaveURL(first);
    await expect(topBar(page).getByTestId('board-title')).toHaveValue(FIRST_BOARD);
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');

    await page.goForward();
    await expect(page).toHaveURL(second);
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Issue tracker');
  });

  test('the strip goes to another board in one tap', async ({ page }) => {
    await openApp(page);
    test.skip((await stageOf(page)) !== 'medium', 'only a medium page starts with the strip');
    const first = page.url();

    await strip(page).getByRole('link', { name: 'Issue tracker' }).click();
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Issue tracker');
    await expect(strip(page).getByRole('link', { name: 'Issue tracker' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await page.goBack();
    await expect(page).toHaveURL(first);
  });

  test('the fixed sidebar folds to the strip, the board gets the room, and the device remembers', async ({
    page,
  }) => {
    await openApp(page);
    test.skip((await stageOf(page)) !== 'expanded', 'only an expanded page has the fixed sidebar');
    const wide = (await pane(page).boundingBox())?.width ?? 0;

    await sidebar(page).getByRole('button', { name: 'Collapse sidebar' }).click();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await expect(strip(page)).toBeVisible();
    await expect(sidebar(page)).toBeHidden();
    // 256 less 56: the board was pushed, not covered.
    await expect.poll(async () => (await pane(page).boundingBox())?.width).toBe(wide + 200);
    await expect(page.getByTestId('expand-sidebar')).toBeFocused();

    await page.reload();
    await expect(page.getByTestId('board-page')).toBeVisible();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await expect(strip(page)).toBeVisible();

    // Unfolding puts it back beside the board: no drawer, nothing over the page.
    await page.getByTestId('expand-sidebar').click();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'fixed');
    await expect(scrim(page)).toHaveCount(0);
    await expect.poll(async () => (await pane(page).boundingBox())?.width).toBe(wide);
    await page.reload();
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'fixed');
  });

  test('a change of size keeps the list: an open drawer stays out until the sidebar is fixed, and the scroll position stays', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 500, height: 560 });
    await openApp(page);
    expect(await stageOf(page)).toBe('compact');
    const list = sidebar(page).getByTestId('sidebar-list');
    const scrollTop = (): Promise<number> => list.evaluate((element) => element.scrollTop);

    await showSidebar(page);
    await list.evaluate((element) => {
      element.scrollTop = 120;
    });
    expect(await scrollTop()).toBe(120);

    // Compact to medium: the drawer is still the drawer.
    await page.setViewportSize({ width: 700, height: 560 });
    await expect(shell(page)).toHaveAttribute('data-stage', 'medium');
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'drawer');
    await expect(strip(page)).toBeVisible();
    expect(await scrollTop()).toBe(120);

    // Medium to expanded: the list is on the page, and nothing covers the board.
    await page.setViewportSize({ width: 1000, height: 560 });
    await expect(shell(page)).toHaveAttribute('data-stage', 'expanded');
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'fixed');
    await expect(scrim(page)).toHaveCount(0);
    await expect(pane(page)).not.toHaveAttribute('inert');
    await expect(sidebar(page)).toBeVisible();
    expect(await scrollTop()).toBe(120);

    // Back to compact: the drawer does not come out by itself.
    await page.setViewportSize({ width: 500, height: 560 });
    await expect(shell(page)).toHaveAttribute('data-stage', 'compact');
    await expect(shell(page)).toHaveAttribute('data-sidebar', 'closed');
    await expect(sidebar(page)).toBeHidden();
    await expect(page.getByTestId('board-page')).toBeVisible();

    // Opened again, it is where it was left.
    await showSidebar(page);
    expect(await scrollTop()).toBe(120);

    // A page too low for the wide layouts is compact whatever its width.
    await hideSidebar(page);
    await page.setViewportSize({ width: 1000, height: 420 });
    await expect(shell(page)).toHaveAttribute('data-stage', 'compact');
    await expect(page.getByTestId('open-sidebar')).toBeVisible();
  });
});

test.describe('categories', () => {
  test('a category folds and unfolds', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    const toggle = categoryToggle(page, 'Operations');
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await expect(boardLink(page, 'Content calendar')).toBeVisible();

    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await expect(boardLink(page, 'Content calendar')).toHaveCount(0);
    await expect(sidebar(page).getByRole('link')).toHaveCount(6);
    // The search of the workspace still finds a board of a folded category.
    await sidebar(page).getByTestId('sidebar-open-search').click();
    await page.getByTestId('search-field').fill('calendar');
    await expect(
      page
        .getByTestId('search-jumps')
        .locator('[data-search-place]', { hasText: 'Content calendar' }),
    ).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('search-dialog')).toHaveCount(0);
    await showSidebar(page);

    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await expect(boardLink(page, 'Content calendar')).toBeVisible();
  });

  test('a category is made, renamed, moved, filled and deleted', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    expect(await categories(page)).toEqual(['Projects', 'Operations', 'Personal', 'General']);
    const dialog = page.getByTestId('category-dialog');
    const name = dialog.getByRole('textbox', { name: 'Category name' });

    // Made: it needs a name, and goes first.
    await sidebar(page).getByTestId('new-category').click();
    await expect(dialog.getByRole('button', { name: 'Create' })).toBeDisabled();
    await name.fill('Ideas');
    await name.press('Enter');
    await expect(dialog).toBeHidden();
    await expect
      .poll(() => categories(page))
      .toEqual(['Ideas', 'Projects', 'Operations', 'Personal', 'General']);
    await expect(category(page, 'Ideas').getByText('No boards or wikis inside')).toBeVisible();

    // Renamed: the field starts with the name as it is.
    await chooseFromMenu(page, categoryMenu(page, 'Ideas'), 'rename');
    await expect(name).toHaveValue('Ideas');
    await name.fill('Later');
    await dialog.getByRole('button', { name: 'Update' }).click();
    await expect
      .poll(() => categories(page))
      .toEqual(['Later', 'Projects', 'Operations', 'Personal', 'General']);

    // Moved down and up again; the first one cannot go further up.
    await chooseFromMenu(page, categoryMenu(page, 'Later'), 'move-down');
    await expect
      .poll(() => categories(page))
      .toEqual(['Projects', 'Later', 'Operations', 'Personal', 'General']);
    await chooseFromMenu(page, categoryMenu(page, 'Later'), 'move-up');
    await expect
      .poll(() => categories(page))
      .toEqual(['Later', 'Projects', 'Operations', 'Personal', 'General']);
    await categoryMenu(page, 'Later').click();
    await expect(page.locator('[data-action="move-up"]')).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(page.locator('[data-action="move-up"]')).toHaveCount(0);

    // Filled from the menu of a board.
    await boardMenu(page, 'Issue tracker').click();
    await page.getByRole('menuitem', { name: 'Move to Later' }).click();
    await expect.poll(() => boardsIn(page, 'Later')).toEqual(['Issue tracker']);

    // Deleted, after a question: its board goes back to the default category.
    await chooseFromMenu(page, categoryMenu(page, 'Later'), 'delete');
    const confirm = page.getByTestId('confirm-dialog');
    await expect(confirm).toContainText('Delete this category?');
    await expect(confirm).toContainText('Later');
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect
      .poll(() => categories(page))
      .toEqual(['Projects', 'Operations', 'Personal', 'General']);
    await expect.poll(() => boardsIn(page, 'General')).toContain('Issue tracker');
  });

  test('the default category cannot be deleted or renamed', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    await categoryMenu(page, 'General').click();
    await expect(page.locator('[data-action="move-up"]')).toBeVisible();
    await expect(page.locator('[data-action="delete"]')).toHaveCount(0);
    // The server keeps its name whatever is sent.
    await expect(page.locator('[data-action="rename"]')).toHaveCount(0);
    await page.keyboard.press('Escape');

    await categoryMenu(page, 'Projects').click();
    await expect(page.locator('[data-action="delete"]')).toBeVisible();
    await expect(page.locator('[data-action="rename"]')).toBeVisible();
  });
});
