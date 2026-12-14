/**
 * Wave 31B-2 real-browser layout & interaction verification:
 * - DiaryPage: comfortable-density rail 0px overhang, wideContent hiding rail (`> 950px`),
 *   `@container/doc` fallback when sidebar widens to 420px at 1440px (prose stays >= 48rem),
 *   and element-box fit across 390/1280/1920/2560
 * - TripScreen + TripNotesNav: vertical column layout at 1440/1536/1920/2560 and element-box fit across 390/1280/1920/2560
 * - WorkspaceGraphPage: canvas width stays constant on click at 1920px, double-click opens cleanly, and element-box fit across 390/1280/1920/2560
 * - TodayHubPage: empty aside explicitly hidden (`data-has-aside="false"`), element-box fit across 390/1280/1920/2560,
 *   and 1920px bounding-box geometry check for long multi-workspace `today-goal-checkins` buttons inside the rail
 */
import { expect, test, type Page } from '@playwright/test';

import { ON_A_CARD } from './address.ts';
import { openDiary } from './diary.support.ts';
import { openApp, showSidebar, sidebar } from './shell.support.ts';
import { openSeededTrip } from './trip.support.ts';
import { goInside } from './wiki.support.ts';

/**
 * Walks every visible element inside `rootSelector` and verifies neither the document nor
 * any unclipped descendant extends past the viewport edges (not masked by AppShell's
 * `overflow-hidden` root).
 */
async function assertContainerFitsViewport(
  page: Page,
  rootSelector: string,
  label: string,
): Promise<void> {
  await expect
    .poll(
      () =>
        page.evaluate((selector: string) => {
          const container = document.querySelector<HTMLElement>(selector);
          if (!container) return [`missing ${selector}`];
          const width = window.innerWidth;
          const out: string[] = [];
          const root = document.documentElement;
          if (root.scrollWidth > root.clientWidth + 1) {
            out.push(`document ${String(root.scrollWidth)} > ${String(root.clientWidth)}`);
          }
          const name = (element: Element): string =>
            element.getAttribute('data-testid') ??
            `${element.tagName.toLowerCase()}.${(element.getAttribute('class') ?? '').trim().slice(0, 40)}`;
          const held = (element: Element): boolean => {
            for (let up = element.parentElement; up && up !== container; up = up.parentElement) {
              if (getComputedStyle(up).overflowX !== 'visible') return true;
            }
            return false;
          };
          for (const element of [container, ...container.querySelectorAll('*')]) {
            const box = element.getBoundingClientRect();
            if (box.width === 0 || box.height === 0) continue;
            if (getComputedStyle(element).visibility === 'hidden') continue;
            if (
              (box.right > width + 1 || box.left < -1) &&
              (element === container || !held(element))
            ) {
              out.push(
                `${name(element)} ${String(Math.round(box.left))}..${String(Math.round(box.right))} (vw ${String(width)})`,
              );
            }
          }
          return out.slice(0, 5);
        }, rootSelector),
      { message: `${label} element-box overflow`, timeout: 5_000 },
    )
    .toEqual([]);
}

test('Diary wide rail fits comfortable density, yields to wideContent, and falls back cleanly at 1440px with a 420px sidebar', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop diary layout verification');
  await page.setViewportSize({ width: 1600, height: 900 });
  await openDiary(page);

  await page.evaluate(() => {
    document.documentElement.setAttribute('data-density', 'comfortable');
  });

  const rail = page.getByTestId('diary-wide-rail');
  const sideCal = page.getByTestId('diary-side-calendar');
  await expect(rail).toBeVisible();
  await expect(sideCal).toBeVisible();

  const overhang = await page.evaluate(() => {
    const railBox = document
      .querySelector('[data-testid="diary-wide-rail"]')
      ?.getBoundingClientRect();
    const calBox = document
      .querySelector('[data-testid="diary-side-calendar"] table')
      ?.getBoundingClientRect();
    if (!railBox || !calBox) return 999;
    return calBox.right - railBox.right;
  });
  expect(overhang, 'comfortable-density calendar overhang in diary-wide-rail').toBeLessThanOrEqual(
    0.5,
  );

  const diaryContent = page.getByTestId('diary-content');
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);

  await page.getByTestId('wide-content-toggle').click();
  await expect(rail).toBeHidden();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBeGreaterThan(950);

  await page.getByTestId('wide-content-toggle').click();
  await expect(rail).toBeVisible();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);

  // At 1440px, widening the sidebar to 420px narrows the diary pane below 73.5rem:
  // `@container doc` drops the rail so prose stays full 48rem (768px).
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(rail).toBeVisible();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);

  const sidebarResizer = page.getByTestId('sidebar-resizer');
  await sidebarResizer.focus();
  await page.keyboard.press('End');
  await expect
    .poll(async () => Math.round((await sidebar(page).boundingBox())?.width ?? 0))
    .toBe(420);
  await expect(rail).toBeHidden();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);

  await sidebarResizer.dblclick();
  await expect(rail).toBeVisible();

  for (const width of [390, 1280, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await assertContainerFitsViewport(page, '[data-testid="diary-page"]', `Diary ${width}px`);
  }
});

test('TripNotesNav switches to vertical column at 1440px and 1536px and fits viewport across 390/1280/1920/2560', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop trip 3-pane breakpoint');
  await openSeededTrip(page);

  for (const width of [390, 1280, 1440, 1536, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    const nav = page.getByTestId('trip-notes-nav');
    await expect(nav).toBeVisible();
    if (width >= 1440) {
      await expect
        .poll(async () => nav.evaluate((el) => getComputedStyle(el).flexDirection))
        .toBe('column');
    }
    await assertContainerFitsViewport(page, '[data-testid="trip-screen"]', `Trip ${width}px`);
  }
});

test('WorkspaceGraphPage keeps canvas width stable on click at 1920px, fits across widths, and opens on double-click', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'wide desktop graph double-click stability');
  await page.setViewportSize({ width: 1920, height: 1080 });
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('open-graph').click();

  const picture = page.getByTestId('graph-picture');
  await expect(picture).toBeVisible();
  const node = page.getByTestId('graph-node').first();
  await expect(node).toBeAttached();

  const widthBefore = Math.round((await picture.boundingBox())?.width ?? 0);
  expect(widthBefore).toBeGreaterThan(400);

  const cardNode = page.locator('[data-testid="graph-node"][data-kind="card"]').first();
  await cardNode.locator('circle').click();
  await expect(page.getByTestId('graph-summary')).toBeVisible();

  const widthAfter = Math.round((await picture.boundingBox())?.width ?? 0);
  expect(widthAfter).toBe(widthBefore);

  for (const width of [390, 1280, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await assertContainerFitsViewport(page, '[data-testid="graph-page"]', `Graph ${width}px`);
  }

  await page.setViewportSize({ width: 1920, height: 1080 });
  await cardNode.locator('circle').dblclick();
  await expect(page).toHaveURL(ON_A_CARD);
});

async function seedLongGoalCheckins(page: Page): Promise<void> {
  await page.evaluate(() => {
    const dev = (
      window as unknown as {
        fvociDev: {
          backend: {
            accountToday: () => Promise<Record<string, unknown>>;
          };
        };
      }
    ).fvociDev;
    const base = dev.backend.accountToday.bind(dev.backend);
    dev.backend.accountToday = async () => {
      const result = await base();
      const wsMetaA = {
        workspaceId: 'ws-long-alpha',
        workspaceName:
          'Extremely Long Cross-Functional Research And Product Engineering Collaboration Workspace 2026',
        orgId: 'org-long-a',
        orgName: 'Global Research Org Alpha',
        isPersonal: false,
      };
      const wsMetaB = {
        workspaceId: 'ws-long-beta',
        workspaceName:
          'Second Extraordinarily Long Quarterly Planning And Operations Workspace Name 2026',
        orgId: 'org-long-b',
        orgName: 'Global Research Org Beta',
        isPersonal: false,
      };
      return {
        ...result,
        cards: [
          {
            workspace: wsMetaA,
            boardId: 'board-1',
            boardTitle: 'Sprint',
            boardIcon: '',
            cardId: 'card-1',
            cardNumber: 42,
            title: 'Verify right-rail goal check-in truncation geometry',
            icon: '',
            dueDate: typeof result.today === 'string' ? result.today : '2026-05-10',
            dueAtMillis: null,
            overdueDays: 0,
            updatedAt: 0,
          },
        ],
        dueGoalCheckins: [
          {
            goalId: 'g-1',
            title: 'Q2 OKR',
            periodLabel: '2026 Q2',
            status: 'on_track',
            lastCheckinAt: null,
            workspace: wsMetaA,
          },
          {
            goalId: 'g-2',
            title: 'Q3 OKR',
            periodLabel: '2026 Q3',
            status: 'at_risk',
            lastCheckinAt: null,
            workspace: wsMetaB,
          },
        ],
      };
    };
  });
}

test('TodayHub hides empty aside, stays overflow-free across 390/1280/1920/2560, and bounds long goal check-ins at 1920px', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'multi-width layout sweep');
  await openApp(page);
  await goInside(page, '/today');
  await expect(page.getByTestId('today-hub-page')).toBeVisible();
  await expect(page.getByTestId('today-hub-skeleton')).toBeHidden();

  const aside = page.getByTestId('today-aside');
  const columns = page.locator('.today-columns');
  await expect(aside).toBeHidden();
  await expect(columns).toHaveAttribute('data-has-aside', 'false');

  for (const width of [390, 1280, 1920, 2560]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(aside).toBeHidden();
    await expect(columns).toHaveAttribute('data-has-aside', 'false');
    await assertContainerFitsViewport(
      page,
      '[data-testid="today-hub-page"]',
      `TodayHub empty ${width}px`,
    );
  }

  // Augment accountToday with a primary card and long multi-workspace due goal check-ins at 1920px.
  await page.setViewportSize({ width: 1920, height: 900 });
  await seedLongGoalCheckins(page);

  await page.getByTestId('today-hub-refresh').click();
  await expect(columns).toHaveAttribute('data-has-aside', 'true');
  await expect(aside).toBeVisible();

  const checkins = page.getByTestId('today-goal-checkins');
  await expect(checkins).toHaveCount(2);

  const asideBox = await aside.boundingBox();
  expect(asideBox).not.toBeNull();
  if (!asideBox) return;

  for (const idx of [0, 1]) {
    const box = await checkins.nth(idx).boundingBox();
    expect(box, `goal check-in #${idx} boundingBox`).not.toBeNull();
    if (!box) continue;
    expect(box.width, `goal check-in #${idx} width inside aside`).toBeLessThanOrEqual(
      asideBox.width + 1,
    );
    expect(box.x, `goal check-in #${idx} left edge inside aside`).toBeGreaterThanOrEqual(
      asideBox.x - 1,
    );
    expect(box.x + box.width, `goal check-in #${idx} right edge inside aside`).toBeLessThanOrEqual(
      asideBox.x + asideBox.width + 1,
    );
    expect(box.x + box.width, `goal check-in #${idx} right edge inside 1920px`).toBeLessThanOrEqual(
      1920 + 1,
    );
  }

  await assertContainerFitsViewport(
    page,
    '[data-testid="today-hub-page"]',
    'TodayHub with long goal check-ins 1920px',
  );
});
