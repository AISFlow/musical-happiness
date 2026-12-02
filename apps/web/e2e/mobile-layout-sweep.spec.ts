/**
 * Mobile viewport (`390x844`, iPhone) layout sweep across all seven primary
 * screens: Today, Board, Wiki, Course, Diary, Org, and `/admin` (PIPA operator
 * console). Verifies zero horizontal overflow (`scrollWidth <= innerWidth`) and
 * that key interactive controls remain visible, within the viewport width, and
 * unobstructed.
 */
import { expect, test, type Locator, type Page } from '@playwright/test';

import { openDiary } from './diary.support.ts';
import { openApp, showSidebar, sidebar, topBar } from './shell.support.ts';
import { goInside, newWiki, pageBody, wikiScreen } from './wiki.support.ts';

test.describe.configure({ timeout: 90_000 });
test.use({ viewport: { width: 390, height: 844 } });

test.beforeEach(({ page: _page }, testInfo) => {
  test.skip(
    testInfo.project.name !== 'mobile',
    '390x844 sweep runs on the mobile project (Chromium and WebKit)',
  );
});

interface OverflowSnapshot {
  innerWidth: number;
  docScrollWidth: number;
  bodyScrollWidth: number;
  offenders: string[];
}

/** Measures document horizontal overflow and names any element extending past `innerWidth`. */
async function measureOverflow(page: Page): Promise<OverflowSnapshot> {
  return page.evaluate(() => {
    const innerWidth = window.innerWidth;
    const offenders: string[] = [];
    for (const el of document.querySelectorAll('*')) {
      const style = getComputedStyle(el);
      if (style.display === 'none' || style.visibility === 'hidden') continue;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 || rect.height === 0) continue;
      // Ignore children safely clipped inside an overflow-scrolling/hidden ancestor.
      let clipped = false;
      let parent = el.parentElement;
      while (parent) {
        const overflowX = getComputedStyle(parent).overflowX;
        if (
          overflowX === 'hidden' ||
          overflowX === 'clip' ||
          overflowX === 'auto' ||
          overflowX === 'scroll'
        ) {
          clipped = true;
          break;
        }
        parent = parent.parentElement;
      }
      if (!clipped && rect.right > innerWidth + 1) {
        const id = el.getAttribute('data-testid') ?? (el.id || el.tagName.toLowerCase());
        offenders.push(`${id}(right=${Math.round(rect.right)}>${innerWidth})`);
        if (offenders.length >= 8) break;
      }
    }
    return {
      innerWidth,
      docScrollWidth: document.documentElement.scrollWidth,
      bodyScrollWidth: document.body.scrollWidth,
      offenders,
    };
  });
}

/** Asserts zero horizontal overflow and that each key control is visible, in-bounds, and unobstructed. */
async function assertScreenFits(
  page: Page,
  screenName: string,
  controls: { name: string; locator: Locator }[],
): Promise<void> {
  const snapshot = await measureOverflow(page);
  expect(
    snapshot.docScrollWidth,
    `${screenName}: documentElement.scrollWidth (${snapshot.docScrollWidth}) > innerWidth (${snapshot.innerWidth}); offenders=${snapshot.offenders.join(', ')}`,
  ).toBeLessThanOrEqual(snapshot.innerWidth);
  expect(
    snapshot.bodyScrollWidth,
    `${screenName}: body.scrollWidth (${snapshot.bodyScrollWidth}) > innerWidth (${snapshot.innerWidth})`,
  ).toBeLessThanOrEqual(snapshot.innerWidth);

  for (const { name, locator } of controls) {
    await expect(locator, `${screenName}: ${name} visible`).toBeVisible();
    await locator.scrollIntoViewIfNeeded();
    const box = await locator.boundingBox();
    expect(box, `${screenName}: ${name} has boundingBox`).not.toBeNull();
    if (!box) continue;
    expect(box.width, `${screenName}: ${name} width > 0`).toBeGreaterThan(0);
    expect(box.height, `${screenName}: ${name} height > 0`).toBeGreaterThan(0);
    expect(box.x, `${screenName}: ${name} not clipped on left`).toBeGreaterThanOrEqual(-0.5);
    expect(
      box.x + box.width,
      `${screenName}: ${name} right (${Math.round(box.x + box.width)}) fits within 390px`,
    ).toBeLessThanOrEqual(snapshot.innerWidth + 0.5);

    const obstructed = await locator.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const cx = Math.min(window.innerWidth - 1, Math.max(0, rect.left + rect.width / 2));
      const cy = Math.min(window.innerHeight - 1, Math.max(0, rect.top + rect.height / 2));
      const hit = document.elementFromPoint(cx, cy);
      if (!hit) return 'elementFromPoint returned null';
      if (hit === el || el.contains(hit) || hit.contains(el)) return '';
      return `covered by ${hit.tagName.toLowerCase()}[data-testid="${hit.getAttribute('data-testid') ?? ''}"]`;
    });
    expect(obstructed, `${screenName}: ${name} not obstructed`).toBe('');
  }
}

test('Today screen fits 390x844 with zero horizontal overflow', async ({ page }) => {
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('open-today-hub').click();
  await expect(page.getByTestId('today-hub-page')).toBeVisible();

  await assertScreenFits(page, 'Today', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'today-hub-tabs', locator: page.getByTestId('today-hub-tabs') },
  ]);
});

test('Board screen fits 390x844 across views with zero horizontal overflow', async ({ page }) => {
  await openApp(page);
  await expect(page.getByTestId('board-page')).toBeVisible();

  await assertScreenFits(page, 'Board (default view)', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'board-page', locator: page.getByTestId('board-page') },
  ]);

  // Switch to the table view of Project schedule if offered in the view picker.
  const switcher = page.getByTestId('view-picker');
  if (await switcher.isVisible()) {
    await assertScreenFits(page, 'Board (view-picker)', [
      { name: 'view-picker', locator: switcher },
    ]);
  }
});

test('Wiki screen fits 390x844 with zero horizontal overflow', async ({ page }) => {
  await openApp(page);
  await newWiki(page, 'Mobile layout wiki');
  await expect(wikiScreen(page)).toBeVisible();

  // Empty wiki state fits 390px before the first page is created.
  await assertScreenFits(page, 'Wiki (empty)', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'open-page-tree', locator: page.getByTestId('open-page-tree') },
    { name: 'wiki-first-page', locator: page.getByTestId('wiki-first-page') },
  ]);

  // Create the first page and verify the page editor fits 390px as well.
  await page.getByTestId('wiki-first-page').click();
  await expect(pageBody(page)).toBeVisible();
  await assertScreenFits(page, 'Wiki (page editor)', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'open-page-tree', locator: page.getByTestId('open-page-tree') },
    { name: 'page-title', locator: page.getByTestId('page-title') },
    { name: 'page-body', locator: pageBody(page) },
  ]);
});

test('Course screen fits 390x844 with zero horizontal overflow', async ({ page }) => {
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await expect(picker).toBeVisible();
  await picker.getByTestId('new-title').fill('Mobile layout course');
  await picker.getByTestId('new-course').click();
  await expect(page.getByTestId('course-screen')).toBeVisible();

  await assertScreenFits(page, 'Course', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'open-unit-tree', locator: page.getByTestId('open-unit-tree') },
  ]);
});

test('Diary screen fits 390x844 with zero horizontal overflow', async ({ page }) => {
  await openDiary(page);

  await assertScreenFits(page, 'Diary', [
    { name: 'open-sidebar', locator: topBar(page).getByTestId('open-sidebar') },
    { name: 'open-search', locator: topBar(page).getByTestId('open-search') },
    { name: 'diary-page', locator: page.getByTestId('diary-page') },
  ]);
});

test('Org administration screen fits 390x844 with zero horizontal overflow', async ({ page }) => {
  await openApp(page, '/?org=1');
  await showSidebar(page);
  const orgLink = sidebar(page).getByTestId('open-organization');
  await expect(orgLink).toBeVisible();
  const href = await orgLink.getAttribute('href');
  expect(href).toMatch(/^\/org\//);
  // Navigate via SPA router so the in-memory `?org=1` stub stays mounted.
  await goInside(page, href ?? '');
  await expect(page.getByTestId('org-page')).toBeVisible();
  await expect(page.getByTestId('org-workspaces')).toBeVisible();

  await assertScreenFits(page, 'Org (overview)', [
    { name: 'org-back', locator: page.getByTestId('org-back') },
    { name: 'new-workspace-name', locator: page.getByTestId('new-workspace-name') },
    { name: 'sso-set-up', locator: page.getByTestId('sso-set-up') },
    { name: 'org-name', locator: page.getByTestId('org-name') },
    { name: 'org-name-save', locator: page.getByTestId('org-name-save') },
    { name: 'org-api-tokens', locator: page.getByTestId('org-api-tokens') },
  ]);

  // Expand the SSO configuration form and verify every field fits within 390px.
  await page.getByTestId('sso-set-up').click();
  await expect(page.getByTestId('sso-issuer')).toBeVisible();
  await assertScreenFits(page, 'Org (SSO form expanded)', [
    { name: 'sso-issuer', locator: page.getByTestId('sso-issuer') },
    { name: 'sso-client', locator: page.getByTestId('sso-client') },
    { name: 'sso-save', locator: page.getByTestId('sso-save') },
  ]);
});

test('PIPA operator console (/admin) fits 390x844 across all 4 tabs with zero horizontal overflow', async ({
  page,
}) => {
  await openApp(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('open-operator-admin').click();
  await expect(page.getByTestId('operator-admin-page')).toBeVisible();

  // Locked step-up gate fits 390px.
  await assertScreenFits(page, '/admin (step-up gate)', [
    { name: 'step-up-password', locator: page.getByTestId('operator-step-up-password') },
    { name: 'step-up-submit', locator: page.getByTestId('operator-step-up-submit') },
  ]);

  await page.getByTestId('operator-step-up-password').fill('operator-pass-1234');
  await page.getByTestId('operator-step-up-submit').click();
  await expect(page.getByTestId('operator-overview-tab')).toBeVisible();

  // Tab 1: Overview
  await assertScreenFits(page, '/admin (Overview)', [
    { name: 'tab-overview', locator: page.getByTestId('operator-tab-overview') },
    { name: 'metric-active-users', locator: page.getByTestId('metric-active-users') },
    { name: 'inspect-submit', locator: page.getByTestId('operator-inspect-submit') },
    { name: 'policies-submit', locator: page.getByTestId('operator-policies-submit') },
  ]);

  // Tab 2: Subjects (including rendered subject card and action controls)
  await page.getByTestId('operator-tab-subjects').click();
  await expect(page.getByTestId('operator-subjects-tab')).toBeVisible();
  await page.getByTestId('operator-search-query').fill('minjun');
  await page.getByTestId('operator-search-reason').fill('Mobile layout sweep check');
  await page.getByTestId('operator-search-submit').click();
  await expect(page.getByTestId('operator-subject-card')).toBeVisible();

  await assertScreenFits(page, '/admin (Subjects)', [
    { name: 'search-submit', locator: page.getByTestId('operator-search-submit') },
    { name: 'subject-card', locator: page.getByTestId('operator-subject-card') },
    { name: 'action-export', locator: page.getByTestId('operator-action-export') },
  ]);

  // Tab 3: Registers (Audit & Privilege logs)
  await page.getByTestId('operator-tab-registers').click();
  await expect(page.getByTestId('operator-registers-tab')).toBeVisible();
  await assertScreenFits(page, '/admin (Registers)', [
    { name: 'tab-registers', locator: page.getByTestId('operator-tab-registers') },
    { name: 'registers-tab', locator: page.getByTestId('operator-registers-tab') },
  ]);

  // Tab 4: Destructions
  await page.getByTestId('operator-tab-destructions').click();
  await expect(page.getByTestId('operator-destructions-tab')).toBeVisible();
  await assertScreenFits(page, '/admin (Destructions)', [
    { name: 'tab-destructions', locator: page.getByTestId('operator-tab-destructions') },
    { name: 'destructions-tab', locator: page.getByTestId('operator-destructions-tab') },
  ]);
});
