/**
 * The goals in a window that is wide and low (1280 by 500): the list and the goal read
 * stand side by side and each scrolls, and the page of the goals scrolls as a whole,
 * since the window is too low for both its rows. The wheel over the list at its end moves
 * the page of the goals on, and at the end of that moves nothing more: the list hands the
 * scroll on, the page of the goals keeps it from what holds it, which the test lets scroll.
 *
 * The world in memory keeps no goals, so the test hands the page a list of its own.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import type { GoalList, GoalView } from '../src/lib/state/goal-types.ts';

import { WORKSPACE } from './address.ts';
import { openApp, stageOf } from './shell.support.ts';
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

/** Puts `target` at the end of what it scrolls. */
const toItsEnd = (target: Locator): Promise<void> =>
  target.evaluate((part) => {
    part.scrollTo(0, part.scrollHeight);
  });

test('the wheel over the list of goals at its end moves the page of the goals on, and nothing above it', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'one wide, low window');
  await openGoals(page);
  // Wide, though low: the list and the goal side by side, as on any desk.
  expect(await stageOf(page)).toBe('expanded');
  const goals = page.getByTestId('goals-page');
  const list = page.getByTestId('goals-list');
  // Both scroll: the list in its row, and the page of the goals, too low for its rows.
  expect((await scrolled(list)).most).toBeGreaterThan(100);
  expect((await scrolled(goals)).most).toBeGreaterThan(20);
  expect(await scrolled(goals)).toMatchObject({ top: 0 });

  // The list is put at its end, not wheeled there: a wheel that began while the list still
  // moved would stay the list's.
  await toItsEnd(list);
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

  // What holds the page of the goals scrolls nowhere as the app is built, whoever keeps the
  // scroll: the test gives it a way to go, and has it say how far it ever went.
  const holder = goals.locator('xpath=..');
  await holder.evaluate((above: HTMLElement) => {
    above.style.overflowY = 'auto';
    above.insertAdjacentHTML('beforeend', '<div style="height: 300px"></div>');
    above.addEventListener('scroll', () => {
      above.dataset.farthest = String(Math.max(Number(above.dataset.farthest), above.scrollTop));
    });
  });
  /**
   * A wheel over the list, with the list and the page of the goals at their ends and what
   * holds them at its start; then wheels back until the list, which takes them, has moved:
   * the one before them is done by then. How far what holds the page of the goals went.
   */
  const pastBothEnds = async (): Promise<number> => {
    await holder.evaluate((above: HTMLElement) => {
      [above.scrollTop, above.dataset.farthest] = [0, '0'];
    });
    for (const within of [goals, list]) await toItsEnd(within);
    expect(await scrolled(holder)).toEqual({ top: 0, most: 300 });
    const [all, rows] = [await scrolled(goals), await scrolled(list)];
    expect(Math.max(all.most - all.top, rows.most - rows.top)).toBeLessThanOrEqual(1);
    await page.mouse.wheel(0, 400);
    const wheelBack = async (): Promise<number> => {
      await page.mouse.wheel(0, -120);
      return (await scrolled(list)).top;
    };
    await expect.poll(wheelBack, { message: 'the list moved back' }).toBeLessThan(rows.top);
    return Number(await holder.getAttribute('data-farthest'));
  };
  // The page of the goals keeps the wheel past its end: what holds it, the first above it
  // with a way to go, stays where it is.
  expect(await pastBothEnds()).toBe(0);
  const keeps = (target: Locator): Promise<string> =>
    target.evaluate((part) => getComputedStyle(part).overscrollBehaviorY);
  expect([await keeps(list), await keeps(goals)]).toEqual(['auto', 'contain']);
  // Told to hand the wheel on, it does, by the same wheel: the way was there to go.
  await goals.evaluate((part: HTMLElement) => {
    part.style.overscrollBehavior = 'auto';
  });
  expect(await pastBothEnds()).toBeGreaterThan(0);
});
