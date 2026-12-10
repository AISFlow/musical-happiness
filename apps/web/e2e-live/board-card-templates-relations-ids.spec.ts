/**
 * Live end-to-end tests for Wave 29N on the real Rust server + PostgreSQL 18:
 * 1. Project unique card IDs (`PREFIX-123`) via board settings, copyable badges,
 *    and `#LAB-1` workspace search + editor autocomplete.
 * 2. Database card templates & recurring schedule via `+ 새 카드` split-button
 *    menu and lazy-loaded template manager sheet (`{{date}}`/`{{week}}`).
 * 3. Two-way board relations: enabling reciprocal sync in `PropertyMenu` and
 *    verifying reciprocal card link updates across paired boards.
 * 4. Responsive viewport audit across 390×844, 1280×800, 1920×1080, 2560×1440.
 */
import { expect, test, type Page } from '@playwright/test';

import { primaryKey } from '../e2e/keyboard.support.ts';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

const VIEWPORTS = [
  { width: 390, height: 844 },
  { width: 1280, height: 800 },
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
] as const;

async function assertNoHorizontalOverflow(page: Page): Promise<void> {
  const { scrollWidth, innerWidth } = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(scrollWidth).toBeLessThanOrEqual(innerWidth);
}

test('card templates, unique PREFIX-123 IDs, and #LAB-1 search work end-to-end across viewports', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('wave29n-tpl');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, {
    title: '제품 운영',
    cards: [{ title: '배포 체크리스트', status: 'To do' }],
  });
  const firstCardId = board.cards['배포 체크리스트'] ?? '';
  const errors = watchErrors(page);

  await page.goto(boardPath(board, board.viewId));
  await signInOnPage(page, owner);

  // 1. Set board card ID prefix to LAB in Properties panel.
  await page.locator('[data-tool="properties"]').click();
  const prefixInput = page.getByTestId('board-card-id-prefix');
  await expect(prefixInput).toBeVisible();
  await prefixInput.fill('lab');
  await prefixInput.press('Enter');
  await page.keyboard.press('Escape');

  const firstCard = page.locator(`[data-card="${firstCardId}"]`);
  await expect(firstCard.locator('[data-card-key="LAB-1"]')).toContainText('LAB-1');

  // 2. Open template split-button menu -> Manage templates -> create weekly recurring template.
  await page.getByTestId('card-template-menu-trigger').click();
  await expect(page.getByTestId('card-template-menu')).toBeVisible();
  await page.getByTestId('card-template-manage').click();
  const dialog = page.getByTestId('card-template-dialog');
  await expect(dialog).toBeVisible();

  await dialog.getByTestId('template-name').fill('주간 회의록 틀');
  await dialog.getByTestId('template-icon').fill('📝');
  await dialog.getByTestId('template-title-pattern').fill('주간 회의록 {{date}} ({{week}})');
  await expect(dialog.getByTestId('template-title-preview')).toContainText('주간 회의록 20');
  await dialog.getByTestId('template-body-markdown').fill('## 안건\n- [ ] 배포 점검');
  await dialog.getByTestId('template-recurrence-kind').selectOption('weekly');
  await dialog.getByTestId('template-recurrence-day').selectOption('1');
  await dialog.getByTestId('template-recurrence-time').fill('09:00');
  await dialog.getByTestId('template-save').click();

  const row = dialog.locator('[data-template-row]').first();
  await expect(row).toContainText('주간 회의록 틀');
  await expect(row).toContainText('Weekly Mon 09:00');

  // 3. Close manager and instantiate via split-button menu -> stamps LAB-2 with expanded title.
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await page.getByTestId('card-template-menu-trigger').click();
  await page.locator('[data-template-id]').first().click();

  await expect(page.getByTestId('card-dialog')).toBeVisible();
  await expect(page.getByTestId('card-location').locator('[data-card-key="LAB-2"]')).toBeVisible();
  await expect(page.getByTestId('card-title')).toHaveValue(
    /^주간 회의록 \d{4}-\d{2}-\d{2} \(\d{4}-W\d{2}\)$/,
  );
  await expect(page.getByTestId('card-body')).toContainText('안건');

  // 4. Close card and find LAB-1 via workspace search (#LAB-1).
  await page.getByTestId('card-close').click();
  await page.keyboard.press(await primaryKey(page, 'k'));
  const search = page.getByTestId('search-dialog');
  await page.getByTestId('search-field').fill('#LAB-1');
  await expect(search).toHaveAttribute('data-status', 'found');
  const hit = search.getByRole('option').first();
  await expect(hit).toHaveAttribute('data-search-hit', firstCardId);
  await expect(hit.locator('[data-card-key="LAB-1"]')).toBeVisible();
  await page.keyboard.press('Escape');

  // 5. Responsive audit across 390×844, 1280×800, 1920×1080, 2560×1440.
  for (const viewport of VIEWPORTS) {
    await page.setViewportSize(viewport);
    await expect(firstCard.locator('[data-card-key="LAB-1"]')).toBeVisible();
    await assertNoHorizontalOverflow(page);
    if (viewport.width === 390) {
      await page.locator('[data-tool="more"]').click();
      await page.locator('[data-action="card-templates"]').click();
      await expect(page.getByTestId('card-template-dialog')).toBeVisible();
      await assertNoHorizontalOverflow(page);
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('card-template-dialog')).toBeHidden();
    }
  }

  expect(errors).toEqual([]);
  await api.dispose();
});

test('two-way board relations create reciprocal property and sync links across boards', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('wave29n-rel');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const projects = await makeBoard(api, {
    title: '프로젝트 보드',
    cards: [{ title: '신규 에디터 출시', status: 'To do' }],
  });
  const tasks = await makeBoard(api, {
    title: '작업 보드',
    cards: [{ title: '스키마 검증', status: 'To do' }],
  });
  const projectCardId = projects.cards['신규 에디터 출시'] ?? '';
  const taskCardId = tasks.cards['스키마 검증'] ?? '';
  const errors = watchErrors(page);

  await page.goto(boardPath(projects, projects.viewId, projectCardId));
  await signInOnPage(page, owner);
  await expect(page.getByTestId('card-properties')).toBeVisible();

  // Add a relation property on Projects board and configure two-way pairing with Tasks board.
  await page.getByTestId('add-property').click();
  await page.locator('[data-action="relation"]').click();
  const menu = page.getByTestId('property-menu');
  await expect(menu).toBeVisible();
  await menu.getByTestId('relation-target-board').selectOption(tasks.boardId);
  await menu.getByTestId('relation-two-way-switch').click();
  await menu.getByTestId('relation-reciprocal-name').fill('연결된 프로젝트');
  await menu.getByTestId('relation-apply-pairing').click();
  await expect(menu).toBeHidden();

  // Pick Task card in the paired relation property.
  const relRow = page.locator('[data-property-type="relation"]').first();
  await relRow.locator('[data-slot="relation-edit"]').click();
  await page.getByRole('option', { name: /스키마 검증/ }).click();
  await page.keyboard.press('Escape');
  await expect(
    relRow.locator(`[data-slot="relation-chip"][data-card-id="${taskCardId}"]`),
  ).toBeVisible();

  // Navigate to Task card on Tasks board and verify reciprocal property + link synced automatically!
  await page.goto(boardPath(tasks, tasks.viewId, taskCardId));
  const taskProps = page.getByTestId('card-properties');
  await expect(taskProps).toContainText('연결된 프로젝트');
  const reciprocalRow = taskProps.locator('[data-property-type="relation"]').first();
  await expect(
    reciprocalRow.locator(`[data-slot="relation-chip"][data-card-id="${projectCardId}"]`),
  ).toBeVisible();

  expect(errors).toEqual([]);
  await api.dispose();
});
