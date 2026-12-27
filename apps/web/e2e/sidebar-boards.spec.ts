/**
 * The boards in the sidebar, end to end, on the in-memory backend: going to one,
 * the button of the search, moving boards (menu, mouse, finger, keyboard),
 * deleting and undo, and "Add board". Its shapes and its categories are in
 * `sidebar.spec.ts`.
 *
 * Every test runs at the three stages (the three projects) unless it says
 * that it is about one of them.
 */
import { expect, test } from '@playwright/test';

import { ON_A_BOARD, ON_A_VIEW } from './address.ts';
import {
  boardLink,
  boardMenu,
  boardsIn,
  categoryToggle,
  chooseFromMenu,
  Finger,
  FIRST_BOARD,
  hideSidebar,
  nextFrame,
  openApp,
  pointOn,
  pressInBar,
  shell,
  showSidebar,
  sidebar,
  sidebarState,
  topBar,
} from './shell.support.ts';

const PROJECTS = ['Project schedule', 'Issue tracker', 'Meeting notes'];
const OPERATIONS = ['Content calendar', 'Customer contacts'];

test.describe('boards in the sidebar', () => {
  test('choosing a board shows it, marks it, and puts it in the address', async ({ page }) => {
    await openApp(page);
    const first = page.url();
    await showSidebar(page);
    await expect(boardLink(page, FIRST_BOARD)).toHaveAttribute('aria-current', 'page');
    // The links are real addresses: a new tab can be opened from them.
    await expect(boardLink(page, 'Issue tracker')).toHaveAttribute('href', ON_A_BOARD);

    await boardLink(page, 'Issue tracker').click();
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Issue tracker');
    await expect(page).not.toHaveURL(first);
    await expect(page.getByTestId('board-page')).toBeVisible();

    await showSidebar(page);
    await expect(boardLink(page, 'Issue tracker')).toHaveAttribute('aria-current', 'page');
    await expect(boardLink(page, FIRST_BOARD)).not.toHaveAttribute('aria-current');
  });

  test('its button opens the search of the workspace, which goes to a board by its title', async ({
    page,
  }) => {
    await openApp(page);
    await showSidebar(page);
    const drawer = (await sidebarState(page)) === 'drawer';
    const button = sidebar(page).getByTestId('sidebar-open-search');
    await expect(button).toHaveAttribute('aria-haspopup', 'dialog');
    await button.click();
    const dialog = page.getByTestId('search-dialog');
    await expect(page.getByTestId('search-field')).toBeFocused();
    // From a drawer, the drawer has gone first: nothing of it is left under the search.
    await expect(shell(page)).toHaveAttribute('data-sidebar', drawer ? 'closed' : 'fixed');

    // A board of a folded category, a hidden one: the titles of every container are found.
    await page.getByTestId('search-field').fill('NOTES');
    const jumps = dialog.getByTestId('search-jumps').locator('[data-place-title]');
    await expect(jumps).toHaveText(['Meeting notes', 'Study notes']);
    await page.getByTestId('search-field').fill('no such board');
    await expect(page.getByTestId('search-said')).toHaveText('Nothing found.');

    await page.getByTestId('search-field').fill('meeting');
    await page.keyboard.press('Enter');
    await expect(dialog).toHaveCount(0);
    await expect(page).toHaveURL(ON_A_VIEW);
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Meeting notes');
    await expect(shell(page)).toHaveAttribute('data-sidebar', drawer ? 'closed' : 'fixed');
  });

  test('a board moves to another category from its menu', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    await boardMenu(page, 'Issue tracker').click();
    await page.getByRole('menuitem', { name: 'Move to Operations' }).click();
    await expect.poll(() => boardsIn(page, 'Operations')).toEqual([...OPERATIONS, 'Issue tracker']);
    expect(await boardsIn(page, 'Projects')).toEqual(
      PROJECTS.filter((title) => title !== 'Issue tracker'),
    );
  });

  test('a board is dragged with the mouse: to another place, into another category, onto a folded one', async ({
    page,
    hasTouch,
  }) => {
    test.skip(hasTouch, 'the mouse belongs to the desktop; a finger has a test of its own');
    // High enough that no drop is at the edge of the list, where it scrolls by itself.
    await page.setViewportSize({ width: 1280, height: 900 });
    await openApp(page);
    await showSidebar(page);
    const address = page.url();
    const overlay = page.locator('[data-drag-overlay]');

    const drag = async (title: string, onto: string, down: number): Promise<void> => {
      const from = await pointOn(boardLink(page, title));
      await page.mouse.move(from.x, from.y);
      await page.mouse.down();
      await page.mouse.move(from.x + 6, from.y + 6, { steps: 3 });
      await expect(overlay).toBeVisible();
      // Twice: the gap that opens moves what is under the pointer.
      for (let pass = 0; pass < 2; pass += 1) {
        const target =
          onto === ''
            ? await pointOn(categoryToggle(page, 'Operations'))
            : await pointOn(boardLink(page, onto), down);
        await page.mouse.move(target.x, target.y, { steps: 8 });
        await nextFrame(page);
      }
      await page.mouse.up();
      await expect(overlay).toHaveCount(0);
    };

    // Within its category: under "Meeting notes".
    await drag('Project schedule', 'Meeting notes', 0.8);
    await expect
      .poll(() => boardsIn(page, 'Projects'))
      .toEqual(['Issue tracker', 'Meeting notes', 'Project schedule']);
    // The release that ended the drag was not a click on a link.
    expect(page.url()).toBe(address);

    // Into another category: above "Customer contacts".
    await drag('Meeting notes', 'Customer contacts', 0.2);
    await expect
      .poll(() => boardsIn(page, 'Operations'))
      .toEqual(['Content calendar', 'Meeting notes', 'Customer contacts']);

    // Onto the heading of a folded category: it is filed last there.
    await categoryToggle(page, 'Operations').click();
    await expect(categoryToggle(page, 'Operations')).toHaveAttribute('aria-expanded', 'false');
    await drag('Project schedule', '', 0.5);
    await categoryToggle(page, 'Operations').click();
    await expect
      .poll(() => boardsIn(page, 'Operations'))
      .toEqual(['Content calendar', 'Meeting notes', 'Customer contacts', 'Project schedule']);

    // Let go outside the list: nothing moves.
    const from = await pointOn(boardLink(page, 'Issue tracker'));
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x + 6, from.y + 6, { steps: 3 });
    await expect(overlay).toBeVisible();
    await page.mouse.move(700, 300, { steps: 8 });
    await nextFrame(page);
    await expect(sidebar(page).getByText('Let go to cancel.')).toBeVisible();
    await page.mouse.up();
    await expect(overlay).toHaveCount(0);
    expect(await boardsIn(page, 'Projects')).toEqual(['Issue tracker']);
  });

  test('a finger that rests on a board picks it up; a finger that moves at once scrolls', async ({
    page,
    hasTouch,
  }) => {
    test.skip(!hasTouch, 'needs a touch screen');
    await openApp(page);
    await showSidebar(page);
    const overlay = page.locator('[data-drag-overlay]');
    const finger = await Finger.on(page);

    await finger.down(await pointOn(boardLink(page, 'Project schedule')));
    await expect(overlay).toBeVisible();
    for (let pass = 0; pass < 2; pass += 1) {
      await finger.move(await pointOn(boardLink(page, 'Meeting notes'), 0.8));
    }
    await finger.up();
    await expect(overlay).toHaveCount(0);
    await expect
      .poll(() => boardsIn(page, 'Projects'))
      .toEqual(['Issue tracker', 'Meeting notes', 'Project schedule']);
    // The lift of the finger opened nothing, and the list is still there.
    await expect(topBar(page).getByTestId('board-title')).toHaveValue(FIRST_BOARD);
    await expect(shell(page)).not.toHaveAttribute('data-sidebar', 'closed');

    // A finger that moves before it has rested is scrolling: nothing is picked up.
    const start = await pointOn(boardLink(page, 'Meeting notes'));
    await finger.down(start);
    await finger.move({ x: start.x, y: start.y - 60 }, 4);
    await expect(overlay).toHaveCount(0);
    await finger.up();
    expect(await boardsIn(page, 'Projects')).toHaveLength(3);
  });

  test('a board is moved with the keyboard, and every step is announced', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    const announcer = sidebar(page).getByTestId('sidebar-announcer');

    await boardLink(page, 'Project schedule').focus();
    await page.keyboard.press('Space');
    await expect(announcer).toHaveText('Picked up Project schedule, position 1 of 3 in Projects.');
    await page.keyboard.press('ArrowDown');
    await expect(announcer).toHaveText('Project schedule, position 2 of 3 in Projects.');
    await page.keyboard.press('Space');
    await expect(announcer).toHaveText('Dropped Project schedule, position 2 of 3 in Projects.');
    await expect
      .poll(() => boardsIn(page, 'Projects'))
      .toEqual(['Issue tracker', 'Project schedule', 'Meeting notes']);
    // The element the document has the focus on: `toBeFocused` asks that the window has the
    // focus too, which a WebKit beside others does not always have.
    await expect
      .poll(() =>
        boardLink(page, 'Project schedule').evaluate((node) => node === document.activeElement),
      )
      .toBe(true);

    // Into the next category.
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowRight');
    await expect(announcer).toContainText('in Operations.');
    await page.keyboard.press('Enter');
    await expect.poll(() => boardsIn(page, 'Operations')).toContain('Project schedule');
    expect(await boardsIn(page, 'Projects')).not.toContain('Project schedule');

    // Escape puts the board back, and is the drag's alone: a drawer stays open.
    await boardLink(page, 'Issue tracker').focus();
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Escape');
    await expect(announcer).toContainText(
      'Cancelled. Issue tracker is back at position 1 of 2 in Projects.',
    );
    expect(await boardsIn(page, 'Projects')).toEqual(['Issue tracker', 'Meeting notes']);
    await expect(shell(page)).not.toHaveAttribute('data-sidebar', 'closed');
  });

  test('the "…" of a board waits for the pointer where there is one, and is always there where there is none', async ({
    page,
  }) => {
    await openApp(page);
    await showSidebar(page);
    const menu = boardMenu(page, 'Issue tracker');
    const canHover = await page.evaluate(() => matchMedia('(hover: hover)').matches);
    if (canHover) {
      await sidebar(page).getByTestId('sidebar-brand').hover();
      await expect(menu).toHaveCSS('opacity', '0');
      await boardLink(page, 'Issue tracker').hover();
      await expect(menu).toHaveCSS('opacity', '1');
      // And for the keyboard: it shows when the row holds the focus.
      await sidebar(page).getByTestId('sidebar-brand').hover();
      await boardLink(page, 'Issue tracker').focus();
      await expect(menu).toHaveCSS('opacity', '1');
    } else {
      await expect(menu).toHaveCSS('opacity', '1');
    }
  });

  test('a deleted board is gone, and undo brings it back', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    await chooseFromMenu(page, boardMenu(page, 'Meeting notes'), 'delete');
    const confirm = page.getByTestId('confirm-dialog');
    await expect(confirm).toContainText('Meeting notes');
    // Asked first: nothing is gone yet, and "Cancel" keeps it.
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(boardLink(page, 'Meeting notes')).toBeVisible();

    await chooseFromMenu(page, boardMenu(page, 'Meeting notes'), 'delete');
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect(boardLink(page, 'Meeting notes')).toHaveCount(0);
    await expect(sidebar(page).getByRole('link')).toHaveCount(7);

    await hideSidebar(page);
    await pressInBar(page, 'undo');
    await showSidebar(page);
    await expect(boardLink(page, 'Meeting notes')).toBeVisible();
    await expect(sidebar(page).getByRole('link')).toHaveCount(8);
  });

  test('deleting the board on the page goes to the first board that is left', async ({ page }) => {
    await openApp(page);
    await showSidebar(page);
    await chooseFromMenu(page, boardMenu(page, FIRST_BOARD), 'delete');
    await page.getByTestId('confirm-dialog').getByRole('button', { name: 'Delete' }).click();
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Issue tracker');
    await expect(page.getByTestId('board-page')).toBeVisible();
    await showSidebar(page);
    await expect(boardLink(page, FIRST_BOARD)).toHaveCount(0);
    await expect(boardLink(page, 'Issue tracker')).toHaveAttribute('aria-current', 'page');
  });

  test('"Add board" makes an empty board with a view and opens it', async ({ page }) => {
    await openApp(page);
    const first = page.url();
    await showSidebar(page);
    await sidebar(page).getByTestId('add-board').click();
    // It asks first: an empty board, or one from a template.
    await page.getByTestId('template-picker').getByTestId('empty-board').click();

    await expect(page).not.toHaveURL(first);
    await expect(page).toHaveURL(ON_A_VIEW);
    await expect(page.getByTestId('board-page')).toBeVisible();
    const title = topBar(page).getByTestId('board-title');
    await expect(title).toHaveValue('');
    await expect(title).toHaveAttribute('placeholder', 'Untitled board');

    await showSidebar(page);
    await expect(sidebar(page).getByRole('link')).toHaveCount(9);
    await expect(boardLink(page, '(Untitled Board)')).toHaveAttribute('aria-current', 'page');
    // A board nobody filed is shown in the default category.
    expect(await boardsIn(page, 'General')).toContain('(Untitled Board)');
  });

  test('creating a private board with initial members includes them atomically', async ({
    page,
  }) => {
    await openApp(page);
    await showSidebar(page);
    await sidebar(page).getByTestId('add-board').click();
    const picker = page.getByTestId('template-picker');
    await picker.getByTestId('new-title').fill('Private Alpha');
    await picker.getByTestId('new-visibility-private').check();

    const scope = picker.getByTestId('new-private-members');
    await expect(scope).toBeVisible();
    const firstAdd = scope.getByTestId('new-private-member-add').first();
    const pickedUserId = await firstAdd.getAttribute('data-user-id');
    expect(pickedUserId).toBeTruthy();
    await firstAdd.click();
    const chosenRow = scope.getByTestId('new-private-member-row').first();
    const pickedName = (await chosenRow.locator('[translate="no"]').textContent())?.trim() ?? '';
    expect(pickedName.length).toBeGreaterThan(0);
    await chosenRow.locator('select').selectOption('commenter');

    await picker.getByTestId('empty-board').click();
    await expect(page.getByTestId('board-page')).toBeVisible();
    await expect(topBar(page).getByTestId('board-title')).toHaveValue('Private Alpha');

    // Opening Share shows the initial member was persisted atomically with the chosen role.
    await hideSidebar(page);
    await pressInBar(page, 'share');
    const shareDialog = page.getByTestId('share-dialog');
    await expect(shareDialog).toBeVisible();
    const membersList = shareDialog.getByTestId('share-members');
    await expect(membersList.locator('li')).toHaveCount(2);
    await expect(shareDialog.getByRole('combobox', { name: `Role of ${pickedName}` })).toHaveValue(
      'commenter',
    );
  });
});
