/**
 * The top bar with everything in it: a timer running on a card with a long name, the
 * board's tools and its readers. It fits its pane at the six sizes the stories are drawn at
 * and on either side of each width where the bar changes. The projects are the densities:
 * `desktop` is compact, the touched ones have buttons a finger wide.
 */
import { expect, test, type Page } from '@playwright/test';

import { STORY_VIEWPORTS } from '../stories/screens/viewports.ts';

import { switchTo } from './diary.support.ts';
import { othersArrive } from './presence.support.ts';
import { openApp, pane, topBar } from './shell.support.ts';
import { topBarFaults } from './top-bar.support.ts';
import { goInside } from './wiki.support.ts';

const LONG_NAME = 'Prepare the quarterly report for the whole organization';

/** Windows whose pane is as wide as given, on either side of a width where the bar changes. */
const EDGES = [
  { boundary: 'columns', windows: [543, 544], panes: [543, 544] },
  { boundary: 'view-row', windows: [759, 760], panes: [703, 704] },
  { boundary: 'expanded', windows: [1095, 1096], panes: [839, 840] },
  { boundary: 'header', windows: [1247, 1248], panes: [991, 992] },
  { boundary: 'wide', windows: [1695, 1696], panes: [1439, 1440] },
] as const;

interface TimerDev {
  workspace: { info: { id: string }; board: { boardId: string } };
  backend: {
    createCard(boardId: string, draft: { title: string; body: object }): Promise<{ id: string }>;
    time: { startTimeEntry(request: object): Promise<unknown> };
  };
}

interface SpaceDev {
  workspace: {
    info: { id: string; role: string };
    createBoard(draft: { title: string }): Promise<{ id: string } | undefined>;
    board: { changeBoard(change: (board: object) => object, label: string): Promise<unknown> };
  };
}

async function startTimer(page: Page, title: string): Promise<void> {
  await page.evaluate(async (name) => {
    const { workspace, backend } = (window as unknown as { fvociDev: TimerDev }).fvociDev;
    const card = await backend.createCard(workspace.board.boardId, {
      title: name,
      body: { type: 'doc', content: [{ type: 'paragraph' }] },
    });
    await backend.time.startTimeEntry({
      workspaceId: workspace.info.id,
      containerId: workspace.board.boardId,
      blockId: card.id,
      kind: 'work',
    });
    // Started elsewhere: the app looks again as the reader comes back to it.
    window.dispatchEvent(new Event('focus'));
  }, title);
  await expect(topBar(page).getByTestId('active-timer-pill')).toBeVisible();
}

/** Nothing in the bar runs over or overlaps, and the board's name keeps `room` pixels. */
async function expectRoom(page: Page, room: number, at: string): Promise<void> {
  const bar = topBar(page);
  await expect.poll(() => topBarFaults(page), { message: at }).toEqual([]);
  const title = await bar.getByTestId('board-title').boundingBox();
  expect(title?.width, `${at}: the board's name`).toBeGreaterThanOrEqual(room);
  const small = await bar.evaluate((element) => {
    const least = document.documentElement.dataset.density === 'comfortable' ? 44 : 24;
    return [...element.querySelectorAll<HTMLElement>('button, a')]
      .map((control) => ({ control, box: control.getBoundingClientRect() }))
      .filter(({ box }) => box.width > 1 && (box.width < least || box.height < least))
      .map(({ control }) => control.dataset.testid);
  });
  expect(small, `${at}: too small to press`).toEqual([]);
}

test.skip(
  () => test.info().project.name === 'middle',
  'the sizes are set here, and it is touched as `mobile` is',
);

for (const readers of [0, 6]) {
  test.describe(`a running timer, the tools and ${String(readers)} other readers`, () => {
    test.beforeEach(async ({ page }) => {
      await openApp(page);
      await startTimer(page, LONG_NAME);
      if (readers > 0) await othersArrive(page, readers);
    });

    test('fit in the bar at the six sizes', async ({ page }) => {
      for (const { width, height } of STORY_VIEWPORTS) {
        await page.setViewportSize({ width, height });
        await expectRoom(page, 56, `${String(width)}×${String(height)}`);
      }
    });

    test('fit in the bar on either side of where it changes', async ({ page }) => {
      const timer = topBar(page).getByTestId('active-timer-pill');
      const bell = topBar(page).getByTestId('open-notifications');
      for (const { boundary, windows, panes } of EDGES) {
        for (const [index, width] of windows.entries()) {
          const inside = panes[index] ?? 0;
          const at = `${boundary}, a pane of ${String(inside)}`;
          await page.setViewportSize({ width, height: 900 });
          await expect
            .poll(async () => (await pane(page).boundingBox())?.width, { message: at })
            .toBe(inside);
          // The tightest is where the tools have just come out of the menu, for a finger.
          await expectRoom(page, boundary === 'columns' ? 24 : 48, at);
          // The timer has a row of its own until the bar has room for it.
          const [pill, tool] = [await timer.boundingBox(), await bell.boundingBox()];
          if (!pill || !tool) throw new Error('no timer or bell');
          if (inside < 840) expect(pill.y, at).toBeGreaterThanOrEqual(tool.y + tool.height - 0.5);
          else expect(pill.x + pill.width, at).toBeLessThanOrEqual(tool.x);
        }
      }
    });
  });
}

/** A board with a long name, open in the reader's own space, whose badge has a lock. */
async function openInOwnSpace(page: Page, title: string): Promise<void> {
  await switchTo(page, 'My space');
  const address = await page.evaluate(async (name) => {
    const { workspace } = (window as unknown as { fvociDev: SpaceDev }).fvociDev;
    const made = await workspace.createBoard({ title: name });
    if (!made) throw new Error('no board made');
    return `/w/${workspace.info.id}/boards/${made.id}`;
  }, title);
  await goInside(page, address);
}

/** The open board under a long name, read by a guest of the space, whose badge says so. */
async function readAsGuest(page: Page, title: string): Promise<void> {
  await page.evaluate(async (name) => {
    const { workspace } = (window as unknown as { fvociDev: SpaceDev }).fvociDev;
    await workspace.board.changeBoard((board) => ({ ...board, title: name }), 'changeBoardTitle');
    workspace.info = { ...workspace.info, role: 'guest' };
  }, title);
}

for (const [whose, open] of [
  ['the reader’s own space', openInOwnSpace],
  ['a space the reader is a guest of', readAsGuest],
] as const) {
  test(`the badge of ${whose} stays off a long name of a board`, async ({ page }) => {
    await openApp(page);
    await startTimer(page, LONG_NAME);
    await open(page, LONG_NAME);
    await expect(topBar(page).getByTestId('board-title')).toHaveValue(LONG_NAME);
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(topBar(page).getByTestId(/^(own-space|guest)-badge$/)).toBeVisible();
    for (const { width, height } of STORY_VIEWPORTS) {
      await page.setViewportSize({ width, height });
      await expectRoom(page, 56, `${String(width)}×${String(height)}`);
    }
    for (const { boundary, windows } of EDGES) {
      for (const width of windows) {
        await page.setViewportSize({ width, height: 900 });
        await expectRoom(page, boundary === 'columns' ? 24 : 48, `a window of ${String(width)}`);
      }
    }
  });
}

test('the focus on the timer stays there as it moves between its row and the bar', async ({
  page,
}) => {
  await openApp(page);
  await startTimer(page, LONG_NAME);
  for (const control of ['active-timer-link', 'active-timer-stop']) {
    await page.setViewportSize({ width: 1095, height: 900 });
    await topBar(page).getByTestId(control).focus();
    for (const width of [1096, 1095]) {
      await page.setViewportSize({ width, height: 900 });
      await expect.poll(async () => (await pane(page).boundingBox())?.width).toBe(width - 256);
      await expect(topBar(page).getByTestId(control)).toBeFocused();
    }
  }
});
