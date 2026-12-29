/**
 * The kanban view on the in-memory backend: columns and cards as the view
 * says, opening and making cards, dragging with a mouse, a finger and the
 * keyboard, several cards at once, the columns themselves, hidden columns,
 * the menus, and a board the reader may only look at. What a pane's width and
 * a pointer decide is in `kanban-panes.spec.ts`.
 *
 * Every test starts from the same seed. The board is given the width it has
 * in its project under the real shell (kanban.support.ts).
 */
import { expect, test } from '@playwright/test';

import { primaryName } from './keyboard.support.ts';
import { ON_A_CARD, placeOf, viewIdOf } from './address.ts';
import {
  announcer,
  cardMenu,
  columnMenu,
  inView,
  IN_PROGRESS,
  PLANNED,
  TASKS,
  card,
  cardsBox,
  column,
  columnNames,
  dialog,
  expectNoDrag,
  Finger,
  grab,
  heading,
  hover,
  kanban,
  nextFrame,
  notice,
  oneColumn,
  openView,
  overlay,
  pointOn,
  titlesIn,
  touch,
  undo,
} from './kanban.support.ts';
import { camera } from './screens.ts';
import { dev } from './shell.support.ts';

/** "Planned" with the card of "In progress" brought to its second place. */
const PLANNED_WITH_DESIGN = ['Build', ...IN_PROGRESS, 'Write the help pages', 'Test', 'Launch'];

test.describe('columns and cards', () => {
  test('the columns and their cards are those of the view, in its order', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    expect(await columnNames(page)).toEqual(['Planned', 'In progress', 'Blocked', 'Done']);
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
    expect(await titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);
    expect(await titlesIn(page, 'Blocked')).toEqual([]);
    await expect(column(page, 'Planned').locator('[data-column-count]')).toContainText('4');

    // A card shows the properties the view turned on, and that it has a body.
    const face = card(page, 'Design the screens');
    await expect(face).toContainText('December 04');
    await expect(face.locator('[data-slot="card-has-body"]')).toBeAttached();
  });

  test('a board view that names no property is grouped by the first that can group', async ({
    page,
  }, info) => {
    await openView(page, info, 'Customer contacts', 'By stage');
    const handle = await dev(page);
    await handle.evaluate(
      async ({ backend }, { boardId, viewId }) => {
        await backend.patchView(boardId, viewId, { updatedFields: { groupBy: '' } });
      },
      { boardId: placeOf(page.url()).boardId, viewId: viewIdOf(page.url()) },
    );
    expect((await columnNames(page)).slice(0, 3)).toEqual(['Lead', 'Talking', 'Proposal sent']);
    await expect(page.getByTestId('hidden-columns')).toContainText('No Stage');
  });

  test('a press on a card opens it, and so does Enter', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await card(page, 'Design the screens').click();
    await expect(dialog(page)).toBeVisible();
    await expect(dialog(page)).toContainText('Design the screens');
    await expect(page).toHaveURL(ON_A_CARD);
    await page.goBack();
    await expect(dialog(page)).toBeHidden();

    await card(page, 'Build').focus();
    await page.keyboard.press('Enter');
    await expect(dialog(page)).toContainText('Build');
  });

  test('"+" in the heading of a column makes a card there and opens it', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await page.getByRole('button', { name: 'New card in Blocked' }).click();
    await expect(dialog(page)).toBeVisible();
    await page.goBack();
    await expect(dialog(page)).toBeHidden();
    expect(await titlesIn(page, 'Blocked')).toEqual(['Untitled']);

    // Undo deletes exactly that card.
    await undo(page);
    await expect(column(page, 'Blocked').locator('[data-card]')).toHaveCount(0);
  });
});

test.describe('dragging cards with a mouse', () => {
  test.skip(({ hasTouch }) => hasTouch, 'a mouse');

  test('a card goes to the place it is dropped at in another column, and undo takes it back', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await grab(page, card(page, 'Design the screens'));
    await hover(page, card(page, 'Write the help pages'), 0.25);
    await expect(page.locator('[data-drag-gap]')).toHaveCount(1);
    await page.mouse.up();
    await expectNoDrag(page);

    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED_WITH_DESIGN);
    expect(await titlesIn(page, 'In progress')).toEqual([]);
    // The drop did not open the card.
    await expect(dialog(page)).toBeHidden();

    // One undo takes back both the column and the place.
    await undo(page);
    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED);
    expect(await titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);
  });

  test('a card is moved within its column, and into an empty one', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await grab(page, card(page, 'Test'));
    await hover(page, card(page, 'Build'), 0.25);
    await page.mouse.up();
    await expect
      .poll(() => titlesIn(page, 'Planned'))
      .toEqual(['Test', 'Build', 'Write the help pages', 'Launch']);

    await grab(page, card(page, 'Write the help pages'));
    await hover(page, cardsBox(page, 'Blocked'), 0.5);
    await page.mouse.up();
    await expect.poll(() => titlesIn(page, 'Blocked')).toEqual(['Write the help pages']);
  });

  test('letting go outside the board cancels, and says so while there', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await grab(page, card(page, 'Test'));
    const header = await pointOn(page.getByTestId('view-header'));
    await page.mouse.move(header.x, header.y, { steps: 8 });
    await expect(notice(page)).toHaveText('Let go to cancel.');
    await expect(kanban(page)).toHaveAttribute('data-outside', '');
    await page.mouse.up();
    await expectNoDrag(page);
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('a window that changes width under a drag cancels it', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await grab(page, card(page, 'Test'));
    await hover(page, card(page, 'Design the screens'), 0.25);
    const size = page.viewportSize();
    if (!size) throw new Error('no viewport');
    await page.setViewportSize({ width: size.width - 200, height: size.height });
    await expectNoDrag(page);
    await expect(announcer(page)).toContainText('Cancelled.');
    await page.mouse.up();
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
    expect(await titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);
    await expect(dialog(page)).toBeHidden();
  });

  test('the selected cards go together: Ctrl adds, Shift takes a range, Escape lets go', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    const modifier = await primaryName(page);
    // The other platform's modifier neither opens nor selects: pressed before the right one,
    // the card is selected once and nothing opened.
    await card(page, 'Write the help pages').focus();
    await page.keyboard.press(`${modifier === 'Meta' ? 'Control' : 'Meta'}+Enter`);
    await page.keyboard.press(`${modifier}+Enter`);
    await expect(page.getByTestId('selection-bar')).toContainText('1 selected');
    await expect(dialog(page)).toBeHidden();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('selection-bar')).toHaveCount(0);

    await card(page, 'Build').click({ modifiers: [modifier] });
    await card(page, 'Test').click({ modifiers: ['Shift'] });
    await expect(page.getByTestId('selection-bar')).toContainText('3 selected');
    await card(page, 'Write the help pages').click({ modifiers: [modifier] });
    await expect(page.getByTestId('selection-bar')).toContainText('2 selected');
    await expect(page.locator('[data-card][data-selected]')).toHaveCount(2);
    // Selecting opened nothing.
    await expect(dialog(page)).toBeHidden();

    await grab(page, card(page, 'Test'));
    await expect(overlay(page).locator('[data-slot="card-count"]')).toHaveText('2');
    await hover(page, card(page, 'Design the screens'), 0.25);
    await page.mouse.up();
    await expect
      .poll(() => titlesIn(page, 'In progress'))
      .toEqual(['Build', 'Test', ...IN_PROGRESS]);
    expect(await titlesIn(page, 'Planned')).toEqual(['Write the help pages', 'Launch']);
    // A selection that was dropped has done its work.
    await expect(page.getByTestId('selection-bar')).toHaveCount(0);

    await card(page, 'Write the help pages').click({ modifiers: [modifier] });
    await expect(page.getByTestId('selection-bar')).toBeVisible();
    await card(page, 'Write the help pages').focus();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('selection-bar')).toHaveCount(0);

    // One undo takes the two cards back.
    await undo(page);
    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('a column is dragged by its heading, and its cards stay in it', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await grab(page, heading(page, 'In progress'));
    const first = await pointOn(column(page, 'Planned'), 0.2);
    await page.mouse.move(first.x - 40, first.y, { steps: 8 });
    await nextFrame(page);
    await expect(page.locator('[data-column-gap]')).toHaveCount(1);
    await page.mouse.up();
    await expectNoDrag(page);
    await expect
      .poll(() => columnNames(page))
      .toEqual(['In progress', 'Planned', 'Blocked', 'Done']);
    expect(await titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);

    // Pressing a card drags the card, not its column.
    await grab(page, card(page, 'Design the screens'));
    await expect(page.locator('[data-drag-gap]')).toHaveCount(1);
    await expect(page.locator('[data-column-gap]')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expectNoDrag(page);

    await undo(page);
    await expect.poll(async () => (await columnNames(page))[0]).toBe('Planned');
  });

  test('a card dropped on a hidden column takes its value and leaves the board', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await columnMenu(page, 'Blocked', 'hide');
    const hidden = page.locator('[data-hidden-column]').filter({ hasText: 'Blocked' });
    await expect(hidden.locator('[data-hidden-count]')).toContainText('0');

    await grab(page, card(page, 'Test'));
    // The hidden columns stand after the last column, out of view: the right edge of the board brings them in.
    const box = await kanban(page).boundingBox();
    if (!box) throw new Error('no board');
    await page.mouse.move(box.x + box.width - 10, box.y + 200, { steps: 8 });
    await expect
      .poll(async () => {
        const zone = await hidden.boundingBox();
        return zone !== null && zone.x + zone.width / 2 < box.x + box.width - 80;
      })
      .toBe(true);
    await hover(page, hidden, 0.5);
    await expect(hidden).toHaveAttribute('data-over', '');
    await expect(page.locator('[data-drag-gap]')).toHaveCount(0);
    await page.mouse.up();
    await expectNoDrag(page);
    await expect(card(page, 'Test')).toHaveCount(0);
    await expect(hidden.locator('[data-hidden-count]')).toContainText('1');

    await page.getByRole('button', { name: 'Show Blocked' }).click();
    expect((await columnNames(page)).at(-1)).toBe('Blocked');
    expect(await titlesIn(page, 'Blocked')).toEqual(['Test']);
  });
});

test.describe('dragging with a finger', () => {
  test.skip(({ hasTouch }) => !hasTouch, 'a finger');

  test('a card is picked up by resting on it and dropped at a place', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    const finger = await Finger.on(page);
    await finger.rest(card(page, 'Test'));
    await expect(kanban(page)).toHaveAttribute('data-dragging', 'pointer');
    await finger.hover(card(page, 'Build'), 0.25);
    await finger.up();
    await expectNoDrag(page);
    await expect
      .poll(() => titlesIn(page, 'Planned'))
      .toEqual(['Test', 'Build', 'Write the help pages', 'Launch']);
    await expect(dialog(page)).toBeHidden();
  });

  test('a swipe that starts on a card scrolls the board and picks nothing up', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    const finger = await Finger.on(page);
    const from = await pointOn(card(page, 'Write the help pages'));
    await finger.down(from);
    await finger.move({ x: from.x - 260, y: from.y }, 8);
    await finger.up();
    await expect(overlay(page)).toHaveCount(0);
    await expect
      .poll(() => kanban(page).evaluate((element) => element.scrollLeft))
      .toBeGreaterThan(0);
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('at the edge of the screen the board goes on to the next column, and the card lands there', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    const finger = await Finger.on(page);
    await finger.rest(card(page, 'Test'));
    // While a card is dragged the board does not come to rest on a column.
    const snap = (): Promise<string> =>
      kanban(page).evaluate((element) => getComputedStyle(element).scrollSnapType);
    expect(await snap()).toBe('none');

    const box = await kanban(page).boundingBox();
    if (!box) throw new Error('no board');
    const scrolled = (): Promise<number> => kanban(page).evaluate((element) => element.scrollLeft);
    const start = await scrolled();
    // Held at the right edge, the board goes on: far enough for another column to be in the middle.
    const edge = { x: box.x + box.width - 12, y: box.y + 140 };
    await finger.move(edge);
    await expect
      .poll(async () => {
        await finger.move(edge, 1);
        return (await scrolled()) - start;
      })
      .toBeGreaterThan(250);
    // Away from the edge the board stays where it is. The card goes to the column in the middle now:
    // which one that is depends on how long the finger was held.
    await finger.move({ x: box.x + box.width / 2, y: box.y + box.height / 2 });
    const stopped = await scrolled();
    await nextFrame(page);
    await nextFrame(page);
    expect(await scrolled()).toBe(stopped);
    const under = await page.evaluate(
      (middle) => {
        const columns = [...document.querySelectorAll<HTMLElement>('[data-column]')];
        const distance = (element: HTMLElement): number => {
          const rect = element.getBoundingClientRect();
          return Math.abs(rect.left + rect.width / 2 - middle);
        };
        columns.sort((first, second) => distance(first) - distance(second));
        return columns[0]?.querySelector('h2')?.textContent.trim() ?? '';
      },
      box.x + box.width / 2,
    );
    expect(under).not.toBe('Planned');
    const before = await titlesIn(page, under);
    await finger.hover(cardsBox(page, under), 0.9);
    await finger.up();
    await expectNoDrag(page);
    await expect.poll(() => titlesIn(page, under)).toEqual([...before, 'Test']);
    expect(await titlesIn(page, 'Planned')).toEqual(['Build', 'Write the help pages', 'Launch']);
    // Where one column shows at a time, the board rests on a column again.
    expect(await snap()).toBe(oneColumn(info) ? 'x mandatory' : 'none');
  });

  test('a column is picked up by resting on its heading', async ({ page }, info) => {
    test.skip(oneColumn(info), 'where columns stand side by side');
    await openView(page, info, ...TASKS);
    const finger = await Finger.on(page);
    await finger.rest(heading(page, 'Planned'));
    const second = await pointOn(column(page, 'In progress'), 0.2);
    await finger.move({ x: second.x + 60, y: second.y });
    await expect(page.locator('[data-column-gap]')).toHaveCount(1);
    await finger.up();
    await expectNoDrag(page);
    await expect
      .poll(async () => (await columnNames(page)).slice(0, 2))
      .toEqual(['In progress', 'Planned']);
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('the device buzzes when a card is picked up, unless the reader turned that off', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await page.evaluate(() => {
      const buzzes: number[] = [];
      Object.assign(window, { buzzes });
      Object.defineProperty(navigator, 'vibrate', {
        value: (duration: number) => {
          buzzes.push(duration);
          return true;
        },
        configurable: true,
      });
    });
    const buzzes = (): Promise<number[]> =>
      page.evaluate(() => (window as unknown as { buzzes: number[] }).buzzes);
    const finger = await Finger.on(page);
    await finger.rest(card(page, 'Test'));
    await finger.up();
    await expectNoDrag(page);
    expect(await buzzes()).toEqual([15]);

    const handle = await dev(page);
    await handle.evaluate(({ workspace }) => workspace.changeSettings({ haptics: false }));
    await expect(kanban(page)).toHaveAttribute('data-haptics', 'false');
    await finger.rest(card(page, 'Test'));
    await finger.up();
    await expectNoDrag(page);
    expect(await buzzes()).toEqual([15]);
  });
});

test.describe('the keyboard', () => {
  test('carries a card to another column and a place in it, and says where it is', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await card(page, 'Design the screens').focus();
    await page.keyboard.press('Space');
    await expect(kanban(page)).toHaveAttribute('data-dragging', 'keyboard');
    await expect(announcer(page)).toHaveText(
      'Picked up Design the screens. In progress, position 1 of 1.',
    );
    await page.keyboard.press('ArrowLeft');
    await expect(announcer(page)).toHaveText('Design the screens: Planned, position 1 of 5.');
    await page.keyboard.press('ArrowDown');
    await expect(page.locator('[data-drag-carried]')).toBeFocused();
    await page.keyboard.press('Space');
    await expect(announcer(page)).toHaveText(
      'Dropped Design the screens in Planned, position 2 of 5.',
    );
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED_WITH_DESIGN);
    // The focus is on the card where it now is.
    await expect(card(page, 'Design the screens')).toBeFocused();

    await undo(page);
    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('Escape puts a carried card back', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await card(page, 'Build').focus();
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('Escape');
    await expectNoDrag(page);
    await expect(announcer(page)).toContainText('Cancelled.');
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
    await expect(card(page, 'Build')).toBeFocused();
  });

  test('carries a column along the row', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await heading(page, 'Planned').focus();
    await page.keyboard.press('Space');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(page.getByTestId('column-announcer')).toHaveText(
      'Column Planned: position 3 of 4.',
    );
    await page.keyboard.press('Enter');
    expect((await columnNames(page)).slice(0, 3)).toEqual(['In progress', 'Blocked', 'Planned']);
    await expect(heading(page, 'Planned')).toBeFocused();
    expect(await titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('carries a card onto a hidden column', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await columnMenu(page, 'Done', 'hide');
    await card(page, 'Design the screens').focus();
    await page.keyboard.press('Space');
    // Past Blocked, the last visible column, to the hidden columns (No Status, then Done).
    for (let step = 0; step < 2; step += 1) await page.keyboard.press('ArrowRight');
    await expect(announcer(page)).toHaveText('Design the screens: hidden column No Status.');
    await page.keyboard.press('ArrowRight');
    await expect(announcer(page)).toHaveText('Design the screens: hidden column Done.');
    await expect(page.locator('[data-drag-carried]')).toBeFocused();
    await page.keyboard.press('Space');
    await expect(card(page, 'Design the screens')).toHaveCount(0);
    await expect(page.locator('[data-hidden-column]').filter({ hasText: 'Done' })).toContainText(
      '2',
    );
  });
});

test.describe('a sorted view', () => {
  const MEETINGS = ['Meeting notes', 'By kind'] as const;

  test('the keyboard chooses the column only, and the sort places the card', async ({
    page,
  }, info) => {
    await openView(page, info, ...MEETINGS);
    const before = await titlesIn(page, 'Weekly');
    expect(before).toHaveLength(2);
    await card(page, 'Design review').focus();
    await page.keyboard.press('Space');
    await expect(announcer(page)).toContainText('This view is sorted');
    await expect(notice(page)).toHaveText(
      'This view is sorted: choose a column, and the sort places the card.',
    );
    // Within a column there is nowhere to go.
    await page.keyboard.press('ArrowDown');
    await expect(announcer(page)).toContainText('This view is sorted');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('Space');
    await expectNoDrag(page);
    await expect(notice(page)).toHaveCount(0);

    const after = await titlesIn(page, 'Weekly');
    expect(after).toHaveLength(3);
    expect(after.filter((title) => title !== 'Design review')).toEqual(before);
    // Where the card stands is where the board store's order of the view puts it.
    const handle = await dev(page);
    const expected = await handle.evaluate(({ workspace: { board } }, id) => {
      const view = board?.view(id);
      if (!view) throw new Error('no view');
      return board?.cardsOf(view).map((shown) => shown.title) ?? [];
    }, viewIdOf(page.url()));
    expect(after).toEqual(expected.filter((title) => after.includes(title)));
  });

  test('a mouse sees the gap where the sort would put the card, wherever it points', async ({
    page,
  }, info) => {
    test.skip(touch(info), 'a mouse');
    await openView(page, info, ...MEETINGS);
    await grab(page, card(page, 'Design review'));
    await expect(notice(page)).toContainText('This view is sorted');
    await hover(page, cardsBox(page, 'Weekly'), 0.1);
    const high = await kanban(page).getAttribute('data-drop-index');
    await hover(page, cardsBox(page, 'Weekly'), 0.95);
    await expect(kanban(page)).toHaveAttribute('data-drop-index', high ?? '');
    await page.mouse.up();
    await expect.poll(async () => (await titlesIn(page, 'Weekly')).length).toBe(3);
    expect(await titlesIn(page, 'Review')).toEqual([]);
  });
});

test.describe('the menu of a card', () => {
  test('"Move to another column" moves the card to the end of that column', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await cardMenu(page, 'Build', 'move');
    await page.locator('[data-action^="to-"]').filter({ hasText: 'In progress' }).click();
    await expect.poll(() => titlesIn(page, 'In progress')).toEqual([...IN_PROGRESS, 'Build']);
    await undo(page);
    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('"Select" takes cards into a selection that moves together', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await cardMenu(page, 'Build', 'select');
    await expect(page.getByTestId('selection-bar')).toContainText('1 selected');
    // From now on a plain press selects.
    await card(page, 'Test').click();
    await expect(page.getByTestId('selection-bar')).toContainText('2 selected');
    await expect(dialog(page)).toBeHidden();

    await cardMenu(page, 'Test', 'move');
    await page.locator('[data-action^="to-"]').filter({ hasText: 'Blocked' }).click();
    await expect.poll(() => titlesIn(page, 'Blocked')).toEqual(['Build', 'Test']);
    await expect(page.getByTestId('selection-bar')).toHaveCount(0);
    // A plain press opens again.
    await card(page, 'Write the help pages').click();
    await expect(dialog(page)).toBeVisible();
  });

  test('deletes without asking, and undo brings the card back', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await cardMenu(page, 'Write the help pages', 'delete');
    await expect(card(page, 'Write the help pages')).toHaveCount(0);
    await expect(page.getByTestId('confirm-dialog')).toHaveCount(0);
    await undo(page);
    await expect.poll(() => titlesIn(page, 'Planned')).toEqual(PLANNED);
  });

  test('duplicates the card into the same column', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await cardMenu(page, 'Design the screens', 'duplicate');
    await expect(card(page, 'Design the screens')).toHaveCount(2);
    expect(await titlesIn(page, 'In progress')).toEqual([...IN_PROGRESS, 'Design the screens']);
  });

  test('copies the address of the card', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await page.evaluate(() => {
      Object.defineProperty(navigator, 'clipboard', {
        value: {
          writeText: (text: string) => {
            document.body.dataset.copied = text;
            return Promise.resolve();
          },
        },
        configurable: true,
      });
    });
    await cardMenu(page, 'Design the screens', 'copy-link');
    await expect(page.getByTestId('link-copied').filter({ hasText: 'Copied!' })).toHaveCount(1);
    const copied = await page.evaluate(() => document.body.dataset.copied ?? '');
    expect(copied).toMatch(/^http/);
    expect(copied).toMatch(ON_A_CARD);
    // The address opens the card.
    await page.goto(copied);
    await expect(dialog(page)).toContainText('Design the screens');
  });
});

test.describe('the menu of a column', () => {
  test('hides a column and shows it again', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await columnMenu(page, 'In progress', 'hide');
    expect(await columnNames(page)).not.toContain('In progress');
    const hidden = page.locator('[data-hidden-column]').filter({ hasText: 'In progress' });
    await expect(hidden.locator('[data-hidden-count]')).toContainText('1');
    await page.getByRole('button', { name: 'Show In progress' }).click();
    expect((await columnNames(page)).at(-1)).toBe('In progress');
    expect(await titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);
  });

  test('moves a column a place to the right and back', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await columnMenu(page, 'Planned', 'right');
    expect((await columnNames(page)).slice(0, 2)).toEqual(['In progress', 'Planned']);
    await columnMenu(page, 'Planned', 'left');
    expect((await columnNames(page)).slice(0, 2)).toEqual(['Planned', 'In progress']);
    await page.getByRole('button', { name: 'Column menu: Planned' }).click();
    await expect(page.locator('[data-action="left"]')).toBeDisabled();
  });

  test('renames a group, gives it another colour, and deletes it after asking', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await columnMenu(page, 'Blocked', 'rename');
    const field = page.getByRole('textbox', { name: 'Group name' });
    await expect(field).toBeFocused();
    await field.fill('Waiting');
    await field.press('Enter');
    expect(await columnNames(page)).toContain('Waiting');

    await columnMenu(page, 'Waiting', 'color');
    await page.getByRole('radio', { name: 'Purple' }).click();
    await expect(column(page, 'Waiting').locator('h2 [data-slot="option-chip"]')).toHaveAttribute(
      'data-color',
      'purple',
    );

    await page.getByRole('button', { name: 'Show No Status' }).click();
    await columnMenu(page, 'In progress', 'delete');
    await expect(page.getByTestId('confirm-dialog')).toContainText(
      'Delete the group “In progress”?',
    );
    await page.getByTestId('confirm-dialog').getByRole('button', { name: 'Delete' }).click();
    expect(await columnNames(page)).not.toContain('In progress');
    // Its cards have a value that names nothing now: they show without one.
    expect(await titlesIn(page, 'No Status')).toEqual(IN_PROGRESS);
    await undo(page);
    await expect.poll(() => titlesIn(page, 'In progress')).toEqual(IN_PROGRESS);
  });

  test('"+ Add a group" adds a column and asks for its name', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await page.getByTestId('add-group').click();
    const field = page.getByRole('textbox', { name: 'Group name' });
    await expect(field).toBeFocused();
    await expect(field).toHaveValue('New group');
    await field.fill('Review');
    await field.press('Enter');
    expect((await columnNames(page)).at(-1)).toBe('Review');
    await page.getByRole('button', { name: 'New card in Review' }).click();
    await expect(dialog(page)).toBeVisible();
  });
});

test.describe('in Korean', () => {
  test.use({ locale: 'ko-KR' });

  test('the words of the board are Korean', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await expect(page.getByTestId('hidden-columns')).toContainText('Status 속성 없음');
    await page.getByRole('button', { name: '카드 메뉴: Design the screens' }).click();
    await expect(page.locator('[data-action="move"]')).toHaveText(/다른 열로 이동/);
    await expect(page.locator('[data-action="duplicate"]')).toHaveText(/복제/);
    await page.keyboard.press('Escape');
    await card(page, 'Test').focus();
    await page.keyboard.press('Space');
    await expect(announcer(page)).toHaveText('집었습니다: Test. Planned, 4개 중 3번째.');
    await page.keyboard.press('Escape');
  });
});

test.describe('a board the reader may only look at', () => {
  test('shows its columns and opens its cards, and offers nothing that changes it', async ({
    page,
  }, info) => {
    await openView(page, info, 'Study notes', 'By subject');
    expect((await columnNames(page)).slice(0, 2)).toEqual(['Algorithms', 'Statistics']);
    await expect(page.getByRole('button', { name: /^New card in/ })).toHaveCount(0);
    await expect(page.getByRole('button', { name: /^Column menu/ })).toHaveCount(0);
    await expect(page.locator('[data-column-new]')).toHaveCount(0);
    await expect(page.getByTestId('add-group')).toHaveCount(0);
    await expect(page.locator('[data-drag-handle]')).toHaveCount(0);

    // The menu of a card only copies its link.
    await page.getByRole('button', { name: 'Card menu: Big O notation' }).click();
    await expect(page.locator('[data-action]')).toHaveCount(1);
    await expect(page.locator('[data-action="copy-link"]')).toBeVisible();
    await page.keyboard.press('Escape');

    // Space picks nothing up, and neither does the pointer.
    const first = card(page, 'Big O notation');
    await first.focus();
    await page.keyboard.press('Space');
    await expect(kanban(page)).not.toHaveAttribute('data-dragging');
    if (!touch(info)) {
      const from = await pointOn(first);
      await page.mouse.move(from.x, from.y);
      await page.mouse.down();
      // Move well outside the card so releasing the button does not fire a click that opens it.
      await page.mouse.move(from.x + 160, from.y + 160, { steps: 4 });
      await expect(overlay(page)).toHaveCount(0);
      await page.mouse.up();
    }
    await first.click({ modifiers: [await primaryName(page)] });
    await expect(dialog(page)).toBeVisible();
    await expect(page.getByTestId('selection-bar')).toHaveCount(0);
  });
});

test.describe('screens', () => {
  test.skip(!process.env.FVOCI_SCREENS, 'pictures are taken only when asked for');

  for (const scheme of ['light', 'dark'] as const) {
    test(`the board, ${scheme}`, async ({ page }, info) => {
      const shoot = await camera(page, 'kanban', scheme);
      await openView(page, info, ...TASKS);
      await columnMenu(page, 'Done', 'hide');
      // Back to the first column: the menu of the hidden one was at the far end.
      await kanban(page).evaluate((element) => {
        element.scrollLeft = 0;
      });
      await expect.poll(() => inView(page, 'Planned')).toBe(true);
      await shoot('board');

      await cardMenu(page, 'Write the help pages', 'select');
      await page.getByRole('button', { name: 'Card menu: Build' }).click();
      await expect(page.locator('[data-action="move"]')).toBeVisible();
      await shoot('card-menu');
      await page.keyboard.press('Escape');

      if (oneColumn(info)) return;
      await openView(page, info, 'Meeting notes', 'By kind');
      await card(page, 'Design review').focus();
      await page.keyboard.press('Space');
      await page.keyboard.press('ArrowLeft');
      await expect(notice(page)).toBeVisible();
      await shoot('sorted-drag');
    });
  }
});
