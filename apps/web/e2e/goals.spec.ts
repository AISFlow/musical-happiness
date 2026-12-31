/**
 * The goals in a window that is wide and low (1280 by 500): the list and the goal read
 * stand side by side and each scrolls, and the page of the goals scrolls as a whole,
 * since the window is too low for both its rows. The wheel over the list at its end moves
 * the page of the goals on, and at the end of that moves nothing more: the list hands the
 * scroll on, the page of the goals keeps it from the shell.
 *
 * The world in memory keeps no goals, so the test hands the page a list of its own.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { GoalList, GoalView } from '../src/lib/state/goal-types.ts';

import { WORKSPACE } from './address.ts';
import { openApp } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test.use({ viewport: { width: 1280, height: 500 } });

/** Gives the page thirty goals to list, more than its list shows at once, and opens them. */
async function openGoals(page: Page): Promise<void> {
  await openApp(page);
  await page.evaluate((workspaceId) => {
    const view = (index: number): GoalView => ({
      goal: {
        id: `goal-${index}`,
        workspaceId,
        parentGoalId: null,
        ownerUserId: '',
        createdBy: '',
        title: `Goal ${index + 1}`,
        description: '',
        periodLabel: '2027',
        startDate: null,
        dueDate: null,
        status: 'on_track',
        sortOrder: index,
        archivedAt: null,
        createdAt: 0,
        updatedAt: 0,
      },
      progressPercent: 0,
      keyResults: [],
      latestCheckin: null,
      needsCheckin: false,
    });
    const goals = Array.from({ length: 30 }, (_, index) => view(index));
    const list: GoalList = { goals, periods: ['2027'], activeCount: 30, activeLimit: 200 };
    Object.assign(window.fvociDev.backend, {
      goals: () => Promise.resolve({ list: () => Promise.resolve(list) }),
    });
  }, WORKSPACE);
  await goInside(page, `/w/${WORKSPACE}/goals`);
  await expect(page.getByTestId('goals-list').getByRole('listitem')).toHaveCount(30);
}

/** How far `target` is scrolled, and how far it can be. */
function scrolled(target: Locator): Promise<{ top: number; most: number }> {
  return target.evaluate((box) => ({
    top: Math.round(box.scrollTop),
    most: box.scrollHeight - box.clientHeight,
  }));
}

/** How far anything that holds `target` is scrolled, and the window with it. */
function scrolledAbove(target: Locator): Promise<number[]> {
  return target.evaluate((box) => {
    const tops = [window.scrollY];
    for (let up = box.parentElement; up; up = up.parentElement) tops.push(up.scrollTop);
    return tops;
  });
}

test('the wheel over the list of goals at its end moves the page of the goals on, and nothing above it', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'one wide, low window');
  await openGoals(page);
  const goals = page.getByTestId('goals-page');
  const list = page.getByTestId('goals-list');
  // Both scroll: the list in its row, and the page of the goals, too low for its rows.
  expect((await scrolled(list)).most).toBeGreaterThan(100);
  expect((await scrolled(goals)).most).toBeGreaterThan(20);
  expect(await scrolled(goals)).toMatchObject({ top: 0 });

  // The list is put at its end, not wheeled there: a wheel that began while the list still
  // moved would stay the list's.
  await list.evaluate((box) => {
    box.scrollTo(0, box.scrollHeight);
  });
  const { top, most } = await scrolled(list);
  expect(most - top).toBeLessThanOrEqual(1);

  const box = await list.boundingBox();
  if (!box) throw new Error('the list of goals is not on the page');
  // Over the list, where the window shows it: its row reaches below the window's edge.
  await page.mouse.move(box.x + box.width / 2, box.y + 60);
  const wheelOn = async (): Promise<number> => {
    await page.mouse.wheel(0, 120);
    return (await scrolled(goals)).top;
  };
  await expect.poll(wheelOn, { message: 'the page of the goals moved on' }).toBeGreaterThan(0);

  // On to the end of the page of the goals, and past it.
  const atItsEnd = async (): Promise<number> => {
    await page.mouse.wheel(0, 400);
    const now = await scrolled(goals);
    return now.most - now.top;
  };
  await expect.poll(atItsEnd).toBeLessThanOrEqual(1);
  await page.mouse.wheel(0, 400);
  // A wheel back, which the list takes, came after the one past the end: by then that one
  // has moved nothing that holds the page of the goals. Nothing there scrolls as the app is
  // built, whoever keeps the scroll: that the page of the goals keeps it, and the list hands
  // it on, is what their styles say.
  const wheelBack = async (): Promise<number> => {
    await page.mouse.wheel(0, -120);
    return (await scrolled(list)).top;
  };
  await expect.poll(wheelBack, { message: 'the list moved back' }).toBeLessThan(top);
  const above = await scrolledAbove(goals);
  expect(above).toEqual(above.map(() => 0));
  const keeps = (target: Locator): Promise<string> =>
    target.evaluate((box) => getComputedStyle(box).overscrollBehaviorY);
  expect([await keeps(list), await keeps(goals)]).toEqual(['auto', 'contain']);
});
