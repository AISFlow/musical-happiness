/**
 * Mobile coarse-pointer (`390x844` and `375x812`, `hasTouch: true`) regression
 * tests covering Phase 2 mobile chrome and layout fixes:
 *   1. `CardHeader`: `card-location` stays readable (`>= 80px`), `#N` chip never
 *      collides with `TimeTargetControl`, and `card-menu` stays within the viewport.
 *   2. `CardProperties`: Korean label `걸리는 시간(분)` is never single-line clipped.
 *   3. `TopBar`: with `ActiveTimerPill` running, `board-title` remains readable and
 *      `open-notifications` + `bar-menu` stay strictly inside the viewport right edge.
 *   4. Calendar `Toolbar`: `calendar-period` keeps readable width (`>= 100px`) with
 *      zero horizontal document overflow.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { boardPath } from './address.ts';
import { openApp, topBar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

const VIEWPORTS = [
  { name: '390x844', width: 390, height: 844 },
  { name: '375x812', width: 375, height: 812 },
] as const;

function rectsOverlap(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.width - 0.5 &&
    a.x + a.width > b.x + 0.5 &&
    a.y < b.y + b.height - 0.5 &&
    a.y + a.height > b.y + 0.5
  );
}

async function boxOf(locator: Locator, label: string): Promise<Rect> {
  await expect(locator, `${label} visible`).toBeVisible();
  const box = await locator.boundingBox();
  expect(box, `${label} boundingBox`).not.toBeNull();
  if (!box) throw new Error(`${label} had no bounding box`);
  return box;
}

async function assertWithinViewport(
  locator: Locator,
  viewportWidth: number,
  label: string,
): Promise<Rect> {
  const box = await boxOf(locator, label);
  expect(box.width, `${label} width > 0`).toBeGreaterThan(0);
  expect(box.x, `${label} left >= -0.5`).toBeGreaterThanOrEqual(-0.5);
  expect(box.x + box.width, `${label} right <= ${String(viewportWidth + 0.5)}`).toBeLessThanOrEqual(
    viewportWidth + 0.5,
  );
  return box;
}

async function assertNoHorizontalOverflow(
  page: Page,
  locator: Locator,
  label: string,
): Promise<void> {
  const docOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(docOverflow, `${label}: document horizontal overflow`).toBeLessThanOrEqual(0);
  const elOverflow = await locator.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(elOverflow, `${label}: element horizontal overflow`).toBeLessThanOrEqual(1);
}

for (const vp of VIEWPORTS) {
  test.describe(`mobile coarse-pointer chrome at ${vp.name}`, () => {
    test.use({
      viewport: { width: vp.width, height: vp.height },
      hasTouch: true,
      locale: 'ko-KR',
      timezoneId: 'Asia/Seoul',
    });

    test.beforeEach(() => {
      test.skip(
        test.info().project.name !== 'mobile',
        '375-390px coarse-pointer chrome regression runs on the mobile project',
      );
    });

    test('CardHeader, CardProperties Korean label, TopBar active timer, and Calendar Toolbar fit without clipping', async ({
      page,
    }) => {
      await openApp(page);

      // Instantiate the Korean welcome template (`fvoci 시작하기`), which includes `걸리는 시간(분)` and `달력`.
      const place = await page.evaluate(async () => {
        type Backend = {
          workspaces(): Promise<{ id: string }[]>;
          templates(workspaceId: string): Promise<{ id: string; title: string }[]>;
          duplicateContainer(
            containerId: string,
            asTemplate: boolean,
            workspaceId: string,
          ): Promise<{ id: string }>;
          views(boardId: string): Promise<{ id: string; title: string }[]>;
        };
        const { backend } = (window as unknown as { fvociDev: { backend: Backend } }).fvociDev;
        const [workspace] = await backend.workspaces();
        if (!workspace) throw new Error('no workspace');
        const templates = await backend.templates(workspace.id);
        const koWelcome = templates.find((tpl) => tpl.title === 'fvoci 시작하기');
        if (!koWelcome) throw new Error('no Korean welcome template');
        const board = await backend.duplicateContainer(koWelcome.id, false, workspace.id);
        const views = await backend.views(board.id);
        const firstView = views[0];
        if (!firstView) throw new Error('no views on Korean welcome board');
        return { boardId: board.id, viewId: firstView.id };
      });
      await goInside(page, boardPath(place.boardId, place.viewId));
      await expect(page.getByTestId('board-page')).toBeVisible();

      const firstCard = page.locator('[data-card]').first();
      await expect(firstCard).toBeVisible();
      await firstCard.click();
      await expect(page.getByTestId('card-dialog')).toBeVisible();

      // 1. CardHeader: card-location >= 80px, #N non-overlapping TimeTargetControl, card-menu within viewport.
      const cardHeader = page.getByTestId('card-header');
      const locationBox = await assertWithinViewport(
        page.getByTestId('card-location'),
        vp.width,
        'card-location',
      );
      expect(locationBox.width, 'card-location width >= 80').toBeGreaterThanOrEqual(80);

      const cardNumberBox = await assertWithinViewport(
        page.getByTestId('card-location').locator('[data-slot="card-number"]'),
        vp.width,
        'card-number',
      );
      const timerStart = page.getByTestId('target-timer-start');
      const timerStartBox = await assertWithinViewport(timerStart, vp.width, 'target-timer-start');
      expect(timerStartBox.width, 'target-timer-start width >= 44').toBeGreaterThanOrEqual(43.5);
      expect(timerStartBox.height, 'target-timer-start height >= 44').toBeGreaterThanOrEqual(43.5);
      expect(
        rectsOverlap(cardNumberBox, timerStartBox),
        'card number must not overlap TimeTargetControl',
      ).toBe(false);

      const timerKindBox = await assertWithinViewport(
        page.getByTestId('target-timer-kind'),
        vp.width,
        'target-timer-kind',
      );
      expect(timerKindBox.width, 'target-timer-kind width >= 44').toBeGreaterThanOrEqual(43.5);

      const cardMenuBox = await assertWithinViewport(
        page.getByTestId('card-menu'),
        vp.width,
        'card-menu',
      );
      expect(cardMenuBox.width, 'card-menu width >= 44').toBeGreaterThanOrEqual(43.5);
      expect(
        rectsOverlap(cardNumberBox, cardMenuBox),
        'card number must not overlap card-menu',
      ).toBe(false);
      await assertNoHorizontalOverflow(page, cardHeader, 'card-header');

      // CardHeader DOM/Tab order: primary row (`card-menu`) precedes wrapped tools (`target-timer-start`) with no CSS `order` inversion.
      const cardOrderCheck = await page.evaluate(() => {
        const menu = document.querySelector('[data-testid="card-menu"]');
        const timer = document.querySelector('[data-testid="target-timer-start"]');
        const tools = document.querySelector('[data-testid="card-header-tools"]');
        if (!menu || !timer || !tools) return null;
        return {
          timerFollowsMenu: Boolean(
            menu.compareDocumentPosition(timer) & Node.DOCUMENT_POSITION_FOLLOWING,
          ),
          toolsOrder: getComputedStyle(tools).order,
        };
      });
      expect(cardOrderCheck).toEqual({ timerFollowsMenu: true, toolsOrder: '0' });

      // 2. CardProperties: Korean label `걸리는 시간(분)` must not be single-line truncated.
      const durationButton = page
        .getByTestId('card-properties')
        .getByTestId('property-name')
        .filter({ hasText: '걸리는 시간(분)' });
      await expect(durationButton).toBeVisible();
      const labelMetrics = await durationButton.locator('span').evaluate((el) => ({
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
        scrollHeight: el.scrollHeight,
        clientHeight: el.clientHeight,
      }));
      expect(
        labelMetrics.scrollWidth,
        `걸리는 시간(분) scrollWidth (${String(labelMetrics.scrollWidth)}) <= clientWidth + 2 (${String(labelMetrics.clientWidth + 2)})`,
      ).toBeLessThanOrEqual(labelMetrics.clientWidth + 2);
      expect(
        labelMetrics.scrollHeight,
        `걸리는 시간(분) scrollHeight (${String(labelMetrics.scrollHeight)}) <= clientHeight + 2 (${String(labelMetrics.clientHeight + 2)})`,
      ).toBeLessThanOrEqual(labelMetrics.clientHeight + 2);

      // 2b. CreateFsrsCardDialog: tags input >= 16px on mobile AND positive visualViewport.offsetTop keeps dialog within [84, 444].
      await page.getByTestId('card-flashcard-add').click();
      const fsrsDialog = page.getByTestId('fsrs-create-dialog');
      await expect(fsrsDialog).toBeVisible();
      const tagsFontSize = await page
        .getByTestId('fsrs-tags-input')
        .evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
      expect(tagsFontSize, 'fsrs-tags-input font-size >= 16px').toBeGreaterThanOrEqual(16);
      await page.evaluate(() => {
        document.documentElement.style.setProperty('--visual-top', '84px');
        document.documentElement.style.setProperty('--visual-height', '360px');
      });
      await expect
        .poll(async () => {
          const box = await fsrsDialog.boundingBox();
          return box !== null && box.y >= 83.5 && box.y + box.height <= 444.5;
        })
        .toBe(true);
      const pannedBox = await boxOf(fsrsDialog, 'fsrs-create-dialog with offsetTop=84');
      expect(pannedBox.y, 'dialog top >= 84').toBeGreaterThanOrEqual(83.5);
      expect(pannedBox.y + pannedBox.height, 'dialog bottom <= 444').toBeLessThanOrEqual(444.5);
      await page.evaluate(() => {
        document.documentElement.style.removeProperty('--visual-top');
        document.documentElement.style.removeProperty('--visual-height');
      });
      await page.keyboard.press('Escape');
      await expect(fsrsDialog).toBeHidden();

      // 3. TopBar with ActiveTimerPill running: BoardTitle visible, NotificationBell + bar-menu inside viewport.
      await timerStart.click();
      await expect(page.getByTestId('target-timer-stop')).toBeVisible();
      await page.getByTestId('card-back').click();
      await expect(page.getByTestId('card-dialog')).toBeHidden();

      const bar = topBar(page);
      await assertWithinViewport(
        page.getByTestId('active-timer-pill'),
        vp.width,
        'active-timer-pill',
      );
      const boardTitleBox = await assertWithinViewport(
        bar.getByTestId('board-title'),
        vp.width,
        'board-title',
      );
      expect(boardTitleBox.width, 'board-title width >= 70').toBeGreaterThanOrEqual(70);
      const bellBox = await assertWithinViewport(
        bar.getByTestId('open-notifications'),
        vp.width,
        'open-notifications',
      );
      const barMenuBox = await assertWithinViewport(
        bar.getByTestId('bar-menu'),
        vp.width,
        'bar-menu',
      );
      expect(boardTitleBox.x + boardTitleBox.width).toBeLessThanOrEqual(bellBox.x + 0.5);
      expect(bellBox.x + bellBox.width).toBeLessThanOrEqual(barMenuBox.x + 0.5);
      await assertNoHorizontalOverflow(page, bar, 'top-bar with active timer');

      // TopBar DOM/Tab order: Row 1 (`open-notifications` -> `bar-menu`) precedes Row 2 (`active-timer-link` -> `active-timer-stop`) with no CSS `order` inversion.
      const topBarOrderCheck = await page.evaluate(() => {
        const bell = document.querySelector('[data-testid="open-notifications"]');
        const more = document.querySelector('[data-testid="bar-menu"]');
        const timerLink = document.querySelector('[data-testid="active-timer-link"]');
        const timerPill = document.querySelector('[data-testid="active-timer-pill"]');
        const wrapper = timerPill?.parentElement;
        if (!bell || !more || !timerLink || !wrapper) return null;
        return {
          moreFollowsBell: Boolean(
            bell.compareDocumentPosition(more) & Node.DOCUMENT_POSITION_FOLLOWING,
          ),
          timerFollowsMore: Boolean(
            more.compareDocumentPosition(timerLink) & Node.DOCUMENT_POSITION_FOLLOWING,
          ),
          wrapperOrder: getComputedStyle(wrapper).order,
        };
      });
      expect(topBarOrderCheck).toEqual({
        moreFollowsBell: true,
        timerFollowsMore: true,
        wrapperOrder: '0',
      });

      await page.getByTestId('active-timer-stop').click();
      await expect(page.getByTestId('active-timer-pill')).toBeHidden();

      // 4. Calendar Toolbar: calendar-period keeps readable width (>= 100px) and no horizontal overflow.
      await page.getByTestId('view-header').locator('[data-tool="views"]').click();
      await page.getByRole('menuitem', { name: '달력', exact: true }).click();
      const calendarToolbar = page.getByTestId('calendar-toolbar');
      await expect(calendarToolbar).toBeVisible();
      const periodBox = await assertWithinViewport(
        page.getByTestId('calendar-period'),
        vp.width,
        'calendar-period',
      );
      expect(periodBox.width, 'calendar-period width >= 100').toBeGreaterThanOrEqual(100);
      await assertWithinViewport(
        page.getByTestId('calendar-undated'),
        vp.width,
        'calendar-undated',
      );
      await assertNoHorizontalOverflow(page, calendarToolbar, 'calendar-toolbar');
    });
  });
}
