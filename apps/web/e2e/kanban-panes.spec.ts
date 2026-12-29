/**
 * The kanban view in the pane and under the pointer it has: one column at a
 * time in a narrow pane, with a tab for each; several beside one another, kept
 * where they were scrolled to as the pane changes width; and what is there
 * for a mouse and for a finger. The rest is in `kanban.spec.ts`.
 */
import { expect, test } from '@playwright/test';

import { scrollTo } from './scroll.support.ts';
import { placeOf } from './address.ts';
import {
  inView,
  TASKS,
  card,
  cardsBox,
  column,
  expectNoDrag,
  fitPane,
  grab,
  heading,
  kanban,
  openView,
  seenResized,
  touch,
} from './kanban.support.ts';
import { dev } from './shell.support.ts';

test.describe('a pane that fits one column', () => {
  /** A phone held upright, whatever the project. */
  const NARROW = 400;

  test('shows a column at a time, with a tab for each', async ({ page }, info) => {
    await openView(page, info, ...TASKS);
    await fitPane(page, NARROW);
    const tabs = page.getByTestId('column-tabs');
    await expect(tabs).toBeVisible();
    await expect(tabs.getByRole('tab')).toHaveCount(5);
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('Planned');
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('4');

    // A column is as wide as the pane less a sliver of its neighbours at either side.
    const box = await column(page, 'Planned').boundingBox();
    expect(box?.width).toBe(Math.min(NARROW - 56, 384));
    expect(await inView(page, 'Planned')).toBe(true);
    expect(await inView(page, 'In progress')).toBe(false);

    // A tab goes to its column.
    await tabs.getByRole('tab', { name: /Blocked/ }).click();
    await expect.poll(() => inView(page, 'Blocked')).toBe(true);
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('Blocked');

    // Scrolled a little further, the board comes to rest on a column, not between two.
    await kanban(page).evaluate((element) => {
      element.scrollBy({ left: 150 });
    });
    await expect
      .poll(async () => {
        const names = ['Blocked', 'Done'];
        const resting = await Promise.all(names.map((name) => inView(page, name)));
        return resting.filter(Boolean).length;
      })
      .toBe(1);
  });

  test('a pane that changes width but still fits one column goes on following the reader', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    // From 440 pixels on, the board and its columns keep their inner width of 24rem.
    await fitPane(page, 480);
    await fitPane(page, 520);
    const tabs = page.getByTestId('column-tabs');
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('Planned');

    // Scrolled on by a column, as a finger or the wheel does: the tab follows.
    await kanban(page).evaluate((element) => {
      element.scrollBy({ left: 384 });
    });
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('In progress');
    await expect.poll(() => inView(page, 'In progress')).toBe(true);
  });

  test('a column picked up by its heading leaves the board on the column looked at', async ({
    page,
  }, info) => {
    test.skip(touch(info), 'a mouse');
    await openView(page, info, ...TASKS);
    await fitPane(page, NARROW);
    const tabs = page.getByTestId('column-tabs');
    await tabs.getByRole('tab', { name: /Blocked/ }).click();
    await expect.poll(() => inView(page, 'Blocked')).toBe(true);
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('Blocked');

    // The column is taken out of the row while it is carried, and put back where it was: the
    // board has not gone to its start meanwhile, nor does the tab name a neighbour.
    await grab(page, heading(page, 'Blocked'));
    await expect(page.locator('[data-column-gap]')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expectNoDrag(page);
    await expect.poll(() => inView(page, 'Blocked')).toBe(true);
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('Blocked');
  });

  test('wider, the tabs go and the columns stand side by side; narrow again, the column looked at is back', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await fitPane(page, NARROW);
    // Enough cards in a column for it to scroll.
    const handle = await dev(page);
    await handle.evaluate(async ({ backend }, boardId) => {
      const cards = await backend.cards(boardId);
      const model = cards.find((shown) => shown.title === 'Design the screens');
      if (!model) throw new Error('no card to copy');
      const { properties } = model.fields;
      for (let count = 1; count <= 14; count += 1)
        await backend.createCard(boardId, { title: `Filler ${count}`, properties });
    }, placeOf(page.url()).boardId);
    await expect(column(page, 'In progress').locator('[data-card]')).toHaveCount(15);

    const tabs = page.getByTestId('column-tabs');
    await tabs.getByRole('tab', { name: /In progress/ }).click();
    await expect.poll(() => inView(page, 'In progress')).toBe(true);
    // Scrolled down in the column, with the focus on a card there.
    const list = cardsBox(page, 'In progress');
    const looked = card(page, 'Filler 9');
    await looked.focus();
    expect(await list.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
    /** The card is in the part of the column that shows. A column that reflows keeps what was in view, not a number of pixels. */
    const stillThere = async (): Promise<boolean> => {
      const box = await looked.boundingBox();
      const within = await list.boundingBox();
      if (!box || !within) return false;
      return box.y + box.height > within.y && box.y < within.y + within.height;
    };
    expect(await stillThere()).toBe(true);

    await fitPane(page, 900);
    await expect(tabs).toBeHidden();
    expect((await column(page, 'In progress').boundingBox())?.width).toBe(256);
    expect(await inView(page, 'In progress')).toBe(true);
    expect(await list.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
    expect(await stillThere()).toBe(true);
    await expect(looked).toBeFocused();

    await fitPane(page, 1040);
    expect((await column(page, 'In progress').boundingBox())?.width).toBe(272);

    await fitPane(page, NARROW);
    await expect(tabs.getByRole('tab', { selected: true })).toContainText('In progress');
    const box = await column(page, 'In progress').boundingBox();
    const within = await kanban(page).boundingBox();
    if (!box || !within) throw new Error('no column');
    expect(Math.abs(box.x + box.width / 2 - (within.x + within.width / 2))).toBeLessThan(2);
    expect(await list.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
    expect(await stillThere()).toBe(true);
    await expect(looked).toBeFocused();
  });
});

test.describe('a pane that fits several columns', () => {
  test('a pane that changes width leaves the board where it was scrolled to', async ({
    page,
  }, info) => {
    await openView(page, info, ...TASKS);
    await fitPane(page, 700);
    await expect(page.getByTestId('column-tabs')).toBeHidden();
    // The first column half out of view at the left: still the one looked at.
    await scrollTo(kanban(page), 150, 0);
    const size = page.viewportSize();
    if (!size) throw new Error('the page has no viewport');
    await seenResized(kanban(page), () =>
      page.setViewportSize({ width: size.width + 40, height: size.height }),
    );
    expect(await kanban(page).evaluate((element) => element.scrollLeft)).toBe(150);
  });
});

test.describe('what a pointer decides', () => {
  test('the menu of a card waits for a pointer that can hover, and is always there for a finger', async ({
    page,
    hasTouch,
  }, info) => {
    await openView(page, info, ...TASKS);
    const button = page.getByRole('button', { name: 'Card menu: Design the screens' });
    const opacity = (): Promise<string> =>
      button.evaluate((element) => getComputedStyle(element).opacity);
    if (hasTouch) {
      expect(await opacity()).toBe('1');
    } else {
      // The button fades in and out: each state is waited for.
      await page.mouse.move(0, 0);
      await expect.poll(opacity).toBe('0');
      await card(page, 'Design the screens').hover();
      await expect.poll(opacity).toBe('1');
      // The keyboard gets to it too: it shows while the card or the button has the focus.
      await page.mouse.move(0, 0);
      await expect.poll(opacity).toBe('0');
      await card(page, 'Design the screens').focus();
      await expect.poll(opacity).toBe('1');
    }
  });

  test('what a finger presses is at least 44 pixels', async ({ page, hasTouch }, info) => {
    test.skip(!hasTouch, 'a finger');
    await openView(page, info, ...TASKS);
    for (const name of [
      'Card menu: Design the screens',
      'Column menu: In progress',
      'New card in In progress',
    ]) {
      const box = await page.getByRole('button', { name }).boundingBox();
      expect(box?.width, name).toBeGreaterThanOrEqual(44);
      expect(box?.height, name).toBeGreaterThanOrEqual(44);
    }
    const bottom = await column(page, 'In progress').locator('[data-column-new]').boundingBox();
    expect(bottom?.height).toBeGreaterThanOrEqual(44);
  });
});
