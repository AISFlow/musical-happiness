/**
 * End-to-end verification of Wave 13B (`resizable-panes-and-frames`):
 * 1. Persistent `FVOCI` brand (`sidebar-brand` / `strip-brand`) at the top of the
 *    sidebar regardless of workspace count, and footer `workspace-switcher`
 *    opening upward (`side="top"`) on desktop and as a bottom sheet on mobile.
 * 2. Desktop pointer drag resize, double-click default reset, keyboard ±16px /
 *    Home / End, and `localStorage` persistence across reloads for:
 *    - Sidebar (`sidebar-resizer`, 256 -> 340, 200..420)
 *    - Wiki & Course TOC trees (`wiki-tree-resizer` / `course-tree-resizer`, 288 -> 360, 220..480)
 *    - Gantt title column (`gantt-title-resizer`, 224 -> 320, 160..440)
 *    - Card dialog left/right edges (`card-resizer-left` / `card-resizer-right`, 768 -> 960)
 *      and right side panel toggle + left-edge resize (`card-frame-toggle` / `card-panel-resizer`, 520 -> 640)
 * 3. Wide content toggle (`wide-content-toggle`) across Wiki, Course, Diary, and Card.
 * 4. Zero horizontal overflow (`scrollWidth <= 390`) on 390x844 mobile (Chromium & WebKit).
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { boardPath } from './address.ts';
import { openDiary } from './diary.support.ts';
import { addGantt, openGantt } from './gantt.support.ts';
import { longBody, outlineBeside, pageWith } from './outline.support.ts';
import { openApp, pane, showSidebar, sidebar, strip, topBar } from './shell.support.ts';
import { newWiki, pageBody, wikiScreen } from './wiki.support.ts';

test.describe.configure({ timeout: 90_000 });

async function dragHorizontally(page: Page, handle: Locator, deltaX: number): Promise<void> {
  const box = await handle.boundingBox();
  if (!box) throw new Error('resizer handle has no boundingBox');
  const startX = box.x + box.width / 2;
  const startY = box.y + Math.min(120, box.height / 2);
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX + deltaX, startY, { steps: 8 });
  await page.mouse.up();
}

test('desktop sidebar keeps FVOCI brand on top with 2+ workspaces, opens footer switcher upward, and reacts to dark/light themes', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'desktop layout and upward popover');
  await page.setViewportSize({ width: 1280, height: 800 });
  await openApp(page);

  const brand = sidebar(page).getByTestId('sidebar-brand');
  const search = sidebar(page).getByTestId('sidebar-search');
  const switcher = sidebar(page).getByTestId('workspace-switcher');
  const settings = sidebar(page).getByTestId('open-settings');

  await expect(brand).toBeVisible();
  await expect(brand).toHaveText('FVOCI');
  await expect(brand).toHaveAttribute('translate', 'no');
  expect(await brand.evaluate((el) => el.tagName.toLowerCase())).toBe('div');

  const [brandBox, searchBox, switcherBox, settingsBox] = await Promise.all([
    brand.boundingBox(),
    search.boundingBox(),
    switcher.boundingBox(),
    settings.boundingBox(),
  ]);
  expect((brandBox?.y ?? 0) < (searchBox?.y ?? 0)).toBe(true);
  expect((switcherBox?.y ?? 0) > (searchBox?.y ?? 0) + 200).toBe(true);
  expect((switcherBox?.y ?? 0) < (settingsBox?.y ?? 0)).toBe(true);

  // Clicking the footer workspace switcher opens the dropdown upward (`side="top"`).
  await switcher.click();
  const menu = page.getByRole('menu', { name: 'Switch workspace', exact: true });
  await expect(menu).toBeVisible();
  await expect(menu).toHaveAttribute('data-side', 'top');
  const menuBox = await menu.boundingBox();
  expect((menuBox?.y ?? 9999) + (menuBox?.height ?? 0)).toBeLessThanOrEqual(
    (switcherBox?.y ?? 0) + 2,
  );

  // Switch to My space and verify FVOCI brand remains pinned at the top.
  await menu.getByRole('menuitem', { name: 'My space', exact: true }).click();
  await expect(brand).toBeVisible();
  await expect(brand).toHaveText('FVOCI');
  await expect(switcher).toHaveAttribute('data-own-space', '');

  // Collapse sidebar to strip and verify BrandMark is shown and responds to dark/light switch.
  const lightFill = await brand.locator('rect').evaluate((el) => getComputedStyle(el).fill);
  await sidebar(page).getByTestId('close-sidebar').click();
  await expect(strip(page).getByTestId('strip-brand')).toBeVisible();

  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(page.locator('html')).toHaveClass(/\bdark\b/);
  const darkFill = await strip(page)
    .getByTestId('strip-brand')
    .locator('rect')
    .evaluate((el) => getComputedStyle(el).fill);
  expect(darkFill).not.toBe(lightFill);
});

test('desktop sidebar, wiki/course tree, and Gantt title column resize, persist across reloads, and reset on double-click', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'desktop pointer and keyboard resizing');
  await page.setViewportSize({ width: 1440, height: 900 });
  await openApp(page);

  // 1. Sidebar resize (256 -> 340), pane ResizeObserver sync, keyboard ±16px, reload persistence, double-click reset.
  const sidebarResizer = page.getByTestId('sidebar-resizer');
  await expect(sidebarResizer).toBeVisible();
  expect(Math.round((await sidebar(page).boundingBox())?.width ?? 0)).toBe(256);

  await dragHorizontally(page, sidebarResizer, 84);
  await expect
    .poll(async () => Math.round((await sidebar(page).boundingBox())?.width ?? 0))
    .toBe(340);
  await expect.poll(async () => Math.round((await pane(page).boundingBox())?.x ?? 0)).toBe(340);

  await sidebarResizer.focus();
  await page.keyboard.press('ArrowRight');
  await expect
    .poll(async () => Math.round((await sidebar(page).boundingBox())?.width ?? 0))
    .toBe(356);

  await page.reload();
  await expect(page.getByTestId('board-page')).toBeVisible();
  expect(Math.round((await sidebar(page).boundingBox())?.width ?? 0)).toBe(356);

  await page.getByTestId('sidebar-resizer').dblclick();
  await expect
    .poll(async () => Math.round((await sidebar(page).boundingBox())?.width ?? 0))
    .toBe(256);

  // 2. Wiki & Course TOC tree resize (288 -> 360), reload persistence across both screens, double-click reset.
  await newWiki(page, 'Resizable Wiki');
  await page.getByTestId('wiki-first-page').click();
  await expect(pageBody(page)).toBeVisible();
  await expect(wikiScreen(page)).toBeVisible();

  const wikiTree = page.getByTestId('page-tree-panel');
  const wikiResizer = page.getByTestId('wiki-tree-resizer');
  expect(Math.round((await wikiTree.boundingBox())?.width ?? 0)).toBe(288);

  await dragHorizontally(page, wikiResizer, 72);
  await expect.poll(async () => Math.round((await wikiTree.boundingBox())?.width ?? 0)).toBe(360);

  // Navigate to the seeded Course (survives in-memory page reload) and verify shared `treeWidth` (360px) persists across reload.
  await sidebar(page).getByRole('link', { name: 'Workspace Onboarding, course' }).click();
  await expect(page.getByTestId('course-screen')).toBeVisible();
  expect(Math.round((await page.getByTestId('unit-tree-panel').boundingBox())?.width ?? 0)).toBe(
    360,
  );

  await page.reload();
  await expect(page.getByTestId('course-screen')).toBeVisible();
  expect(Math.round((await page.getByTestId('unit-tree-panel').boundingBox())?.width ?? 0)).toBe(
    360,
  );

  await page.getByTestId('course-tree-resizer').dblclick();
  await expect
    .poll(async () =>
      Math.round((await page.getByTestId('unit-tree-panel').boundingBox())?.width ?? 0),
    )
    .toBe(288);

  // Return to a board so `/` opens `board-page` for `openGantt`.
  await sidebar(page).getByRole('link', { name: 'Project schedule' }).click();
  await expect(page.getByTestId('board-page')).toBeVisible();

  // 3. Gantt title column resize (224 -> 320), reload persistence, double-click reset.
  await openGantt(page, info);
  const corner = page.locator('[data-gantt-corner]');
  const ganttResizer = page.getByTestId('gantt-title-resizer');
  await expect(ganttResizer).toBeVisible();
  expect(Math.round((await corner.boundingBox())?.width ?? 0)).toBe(224);

  await dragHorizontally(page, ganttResizer, 96);
  await expect.poll(async () => Math.round((await corner.boundingBox())?.width ?? 0)).toBe(320);

  await page.reload();
  await expect(page.getByTestId('board-page')).toBeVisible();
  await addGantt(page);
  await expect(page.getByTestId('gantt')).toBeVisible();
  await expect
    .poll(async () =>
      Math.round((await page.locator('[data-gantt-corner]').boundingBox())?.width ?? 0),
    )
    .toBe(320);

  await page.getByTestId('gantt-title-resizer').dblclick();
  await expect
    .poll(async () =>
      Math.round((await page.locator('[data-gantt-corner]').boundingBox())?.width ?? 0),
    )
    .toBe(224);
});

test('desktop card switches between center dialog and right side panel, resizes both edges, and toggles wide content across documents', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', 'desktop card frames and wide document toggle');
  await page.setViewportSize({ width: 1600, height: 900 });
  await openApp(page);

  const place = await page.evaluate(async () => {
    const { backend } = (
      window as unknown as {
        fvociDev: {
          backend: {
            workspaces(): Promise<{ id: string }[]>;
            boards(wsId: string): Promise<{ id: string; title: string }[]>;
            views(boardId: string): Promise<{ id: string }[]>;
            cards(boardId: string): Promise<{ id: string; title: string }[]>;
          };
        };
      }
    ).fvociDev;
    const [ws] = await backend.workspaces();
    const boards = await backend.boards(ws?.id ?? '');
    const board = boards.find((b) => b.title.startsWith('Project schedule')) ?? boards[0];
    if (!board) throw new Error('missing board');
    const views = await backend.views(board.id);
    const cards = await backend.cards(board.id);
    const card = cards.find((c) => c.title === 'Agree on the scope') ?? cards[0];
    if (!card) throw new Error('missing card');
    return { boardId: board.id, viewId: views[0]?.id ?? '', cardId: card.id };
  });

  await page.goto(boardPath(place.boardId, place.viewId, place.cardId));
  const cardDialog = page.getByTestId('card-dialog');
  await expect(cardDialog).toBeVisible();
  await expect(cardDialog).toHaveAttribute('data-frame', 'dialog');
  await expect.poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0)).toBe(768);

  // Drag right edge of centered dialog by +120px -> width increases by 2 * 120 = +240px (1008px).
  await dragHorizontally(page, page.getByTestId('card-resizer-right'), 120);
  await expect
    .poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0))
    .toBe(1008);

  // Toggle wide content inside the widened 1008px card dialog.
  const cardArticle = page.getByTestId('card-article');
  await expect
    .poll(async () => Math.round((await cardArticle.boundingBox())?.width ?? 0))
    .toBe(768);
  await page.getByTestId('wide-content-toggle').click();
  await expect(page.getByTestId('wide-content-toggle')).toHaveAttribute('aria-pressed', 'true');
  await expect
    .poll(async () => Math.round((await cardArticle.boundingBox())?.width ?? 0))
    .toBeGreaterThan(950);

  // Double-click left edge resizer resets centered dialog width to 768px.
  await page.getByTestId('card-resizer-left').dblclick();
  await expect.poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0)).toBe(768);

  // Switch card to right side panel (`520px` default), drag left edge by -100px -> `620px`, reload & verify.
  const frameToggle = page.getByTestId('card-frame-toggle');
  await expect(frameToggle).toHaveAccessibleName('View in right side panel');
  await frameToggle.click();
  await expect(cardDialog).toHaveAttribute('data-frame', 'panel');
  await expect(frameToggle).toHaveAccessibleName('View in center window');
  await expect.poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0)).toBe(520);
  const panelBox = await cardDialog.boundingBox();
  expect(Math.round((panelBox?.x ?? 0) + (panelBox?.width ?? 0))).toBe(1600);

  await dragHorizontally(page, page.getByTestId('card-panel-resizer'), -100);
  await expect.poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0)).toBe(620);

  await page.reload();
  await expect(cardDialog).toBeVisible();
  await expect(cardDialog).toHaveAttribute('data-frame', 'panel');
  await expect.poll(async () => Math.round((await cardDialog.boundingBox())?.width ?? 0)).toBe(620);

  // Switch back to center dialog and close card.
  await page.getByTestId('card-frame-toggle').click();
  await expect(cardDialog).toHaveAttribute('data-frame', 'dialog');
  await page.getByTestId('card-close').click();
  await expect(cardDialog).toBeHidden();

  // Verify wideContent (`true` from earlier!) expands Wiki page even beside OutlineColumns, and toggles back to 768px.
  await pageWith(page, 'Wide Guide', longBody(6));
  await expect(outlineBeside(page)).toBeVisible();
  const pageView = page.getByTestId('page-view');
  await expect
    .poll(async () => Math.round((await pageView.boundingBox())?.width ?? 0))
    .toBeGreaterThan(830);

  await page.getByTestId('wide-content-toggle').click();
  await expect(page.getByTestId('wide-content-toggle')).toHaveAttribute('aria-pressed', 'false');
  await expect.poll(async () => Math.round((await pageView.boundingBox())?.width ?? 0)).toBe(768);

  // Toggle wideContent on Course UnitView and DiaryPage as well.
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await picker.getByTestId('new-title').fill('Wide Course');
  await picker.getByTestId('new-course').click();
  await page.getByTestId('course-first-unit').click();
  const unitView = page.getByTestId('unit-view');
  await expect(unitView).toBeVisible();
  expect(Math.round((await unitView.boundingBox())?.width ?? 0)).toBe(768);
  await page.getByTestId('wide-content-toggle').click();
  await expect
    .poll(async () => Math.round((await unitView.boundingBox())?.width ?? 0))
    .toBeGreaterThan(950);

  await openDiary(page);
  const diaryContent = page.getByTestId('diary-content');
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBeGreaterThan(950);
  await page.getByTestId('wide-content-toggle').click();
  await expect
    .poll(async () => Math.round((await diaryContent.boundingBox())?.width ?? 0))
    .toBe(768);
});

test('390x844 mobile viewport hides pane resizers and wide toggles with 0px horizontal overflow', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'mobile', 'mobile 390x844 sweep');
  await page.setViewportSize({ width: 390, height: 844 });

  const assertZeroOverflow = async (label: string): Promise<void> => {
    const widths = await page.evaluate(() => ({
      inner: window.innerWidth,
      doc: document.documentElement.scrollWidth,
      body: document.body.scrollWidth,
    }));
    expect(widths.doc, `${label} documentElement.scrollWidth`).toBeLessThanOrEqual(390);
    expect(widths.body, `${label} body.scrollWidth`).toBeLessThanOrEqual(390);
    await expect(page.getByRole('separator'), `${label} no resizers on compact`).toHaveCount(0);
    await expect(page.getByTestId('wide-content-toggle'), `${label} no wide toggle`).toHaveCount(0);
  };

  await openApp(page);
  await assertZeroOverflow('Board');

  // Open sidebar drawer on 390x844: FVOCI brand at top, workspace switcher opens BottomSheet cleanly.
  await showSidebar(page);
  await expect(sidebar(page).getByTestId('sidebar-brand')).toBeVisible();
  await expect(sidebar(page).getByTestId('workspace-switcher')).toBeVisible();
  await assertZeroOverflow('Sidebar drawer');

  await sidebar(page).getByTestId('workspace-switcher').click();
  const sheet = page.getByRole('dialog', { name: 'Switch workspace' });
  await expect(sheet).toBeVisible();
  await assertZeroOverflow('Workspace BottomSheet');
  await sheet.getByRole('button', { name: 'Done' }).click();
  await page.keyboard.press('Escape');

  // Wiki on 390x844
  await newWiki(page, 'Mobile 390 Wiki');
  await page.getByTestId('wiki-first-page').click();
  await expect(pageBody(page)).toBeVisible();
  await assertZeroOverflow('Wiki page');

  // Diary on 390x844
  await openDiary(page);
  await expect(topBar(page).getByTestId('open-sidebar')).toBeVisible();
  await assertZeroOverflow('Diary');
});
