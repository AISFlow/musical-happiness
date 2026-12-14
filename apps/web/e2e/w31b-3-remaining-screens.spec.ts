/**
 * Wave 31B-3 real-browser 4-viewport verification (`390x844`, `1280x800`,
 * `1920x1080`, `2560x1440`) on Chromium and Linux WebKit across all 5 remaining
 * screens (Board, Wiki, Journal, Migration Hub, Operator Admin) plus the calm
 * `SpaceBadge` own-space indicator.
 */
import { expect, test, type Page } from '@playwright/test';

import { WORKSPACE } from './address.ts';
import { switchTo } from './diary.support.ts';
import { hideSidebar, openApp, shell, showSidebar, sidebar, topBar } from './shell.support.ts';
import { goInside, newWiki } from './wiki.support.ts';

const VIEWPORTS = [
  { width: 390, height: 844, label: '390x844' },
  { width: 1280, height: 800, label: '1280x800' },
  { width: 1920, height: 1080, label: '1920x1080' },
  { width: 2560, height: 1440, label: '2560x1440' },
] as const;

/**
 * Walks every visible element inside `rootSelector` and verifies neither the
 * document nor any unclipped descendant extends past the viewport edges.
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

/** Restores desktop viewport and waits for the shell's ResizeObserver stage to settle (WebKit). */
async function resetDesktopShell(page: Page): Promise<void> {
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(shell(page)).toHaveAttribute('data-stage', 'expanded');
  await expect(shell(page)).not.toHaveAttribute('data-sidebar', 'closed');
}

test('Board, Wiki, Journal, Migration Hub, Operator Admin, and SpaceBadge fit all 4 viewports cleanly', async ({
  page,
}, info) => {
  test.skip(info.project.name !== 'desktop', '4-viewport matrix runs on desktop project');
  test.setTimeout(120_000);

  // 1. Board across all 4 viewports (switch from Gantt to Status board; Kanban widens at >= 1920px).
  await page.setViewportSize({ width: 1280, height: 800 });
  await openApp(page);
  await expect(page.getByTestId('board-page')).toBeVisible();
  await page.getByTestId('view-header').locator('[data-tool="views"]').click();
  await page.getByRole('menuitem', { name: 'Status board', exact: true }).click();
  await expect(page.getByTestId('kanban-board')).toBeVisible();
  for (const vp of VIEWPORTS) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await assertContainerFitsViewport(page, '[data-testid="board-page"]', `Board ${vp.label}`);
    if (vp.width >= 1920) {
      const colWidth = await page
        .locator('[data-testid="kanban-board"] > [data-column]')
        .first()
        .evaluate((el) => Math.round(el.getBoundingClientRect().width));
      expect(colWidth, `Board column width at ${vp.label}`).toBeGreaterThanOrEqual(300);
    }
  }

  // 2. Wiki across all 4 viewports (prose column stays 48rem = 768px on wide monitors).
  await resetDesktopShell(page);
  await newWiki(page, 'Wide Reading Wiki');
  await page.getByTestId('wiki-first-page').click();
  await expect(page.getByTestId('page-view')).toBeVisible();
  for (const vp of VIEWPORTS) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await assertContainerFitsViewport(page, '[data-testid="wiki-screen"]', `Wiki ${vp.label}`);
    if (vp.width >= 1920) {
      const proseWidth = await page
        .getByTestId('page-view')
        .evaluate((el) => Math.round(el.getBoundingClientRect().width));
      expect(proseWidth, `Wiki prose measure at ${vp.label}`).toBe(768);
    }
  }

  // 3. Journal across all 4 viewports (persistent rail + 48-52rem measure inside 90rem frame; zero Diary widgets).
  await resetDesktopShell(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await picker.getByTestId('new-title').fill('Lab Logbook');
  await picker.getByTestId('new-journal').click();
  await expect(page.getByTestId('journal-screen')).toBeVisible();
  await page.getByTestId('journal-new-entry').click();
  await expect(page.getByTestId('journal-entry-view')).toBeVisible();
  await expect(page.getByTestId('diary-mood')).toHaveCount(0);
  await expect(page.getByTestId('diary-weather')).toHaveCount(0);
  await expect(page.getByTestId('diary-place')).toHaveCount(0);
  for (const vp of VIEWPORTS) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await assertContainerFitsViewport(
      page,
      '[data-testid="journal-screen"]',
      `Journal ${vp.label}`,
    );
    if (vp.width >= 1920) {
      const screenWidth = await page
        .getByTestId('journal-screen')
        .evaluate((el) => Math.round(el.getBoundingClientRect().width));
      expect(screenWidth, `Journal 90rem frame at ${vp.label}`).toBeLessThanOrEqual(1441);
      if (vp.width === 1920) {
        const resizerValue = Number(
          await page.getByTestId('journal-timeline-resizer').getAttribute('aria-valuenow'),
        );
        expect(resizerValue, 'Journal timeline resizer reports a positive width').toBeGreaterThan(
          0,
        );
        const railWidth = await page
          .locator('[data-testid="journal-screen"] > aside.journal-rail')
          .evaluate((el) => Math.round(el.getBoundingClientRect().width));
        expect(
          Math.abs(railWidth - resizerValue),
          'Journal timeline rail width matches PaneResizer aria-valuenow',
        ).toBeLessThanOrEqual(2);

        const entryView = page.getByTestId('journal-entry-view');
        const narrowMeasure = await entryView.evaluate((el) =>
          Math.round(el.getBoundingClientRect().width),
        );
        expect(narrowMeasure, 'Journal default measure <= 52rem (832px)').toBeLessThanOrEqual(833);

        await page.getByTestId('wide-content-toggle').click();
        await expect(entryView).toHaveAttribute('data-wide', '');
        const wideMeasure = await entryView.evaluate((el) =>
          Math.round(el.getBoundingClientRect().width),
        );
        expect(wideMeasure, 'Journal wide-content mode expands beyond 52rem').toBeGreaterThan(832);
        await assertContainerFitsViewport(
          page,
          '[data-testid="journal-screen"]',
          `Journal wide ${vp.label}`,
        );

        await page.getByTestId('wide-content-toggle').click();
        await expect(entryView).not.toHaveAttribute('data-wide', '');
      }
    }
  }

  // 4. Migration Hub across all 4 viewports (`stacked` -> `two-pane` -> `wide` 90rem 3-pane).
  await resetDesktopShell(page);
  await goInside(page, `/w/${WORKSPACE}/migrate`);
  await expect(page.getByTestId('migration-hub-page')).toBeVisible();
  for (const vp of VIEWPORTS) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await assertContainerFitsViewport(
      page,
      '[data-testid="migration-hub-page"]',
      `MigrationHub ${vp.label}`,
    );
    if (vp.width === 390) {
      await expect(page.getByTestId('migration-hub-page')).toHaveAttribute(
        'data-layout',
        'stacked',
      );
      const pillBox = await page.getByTestId('bridge-pill-notion').boundingBox();
      expect(
        pillBox?.height ?? 0,
        'SoftLandingBridge pill >= 44px at 390px',
      ).toBeGreaterThanOrEqual(44);
    }
    if (vp.width >= 1920) {
      await expect(page.getByTestId('migration-hub-page')).toHaveAttribute('data-layout', 'wide');
    }
  }

  // 5. Operator Admin across all 4 viewports (sticky left vertical nav on wide, horizontal strip on 390px, 90rem cap, calm notice).
  await resetDesktopShell(page);
  await showSidebar(page);
  await sidebar(page).getByTestId('open-operator-admin').click();
  await expect(page.getByTestId('operator-admin-page')).toBeVisible();
  await expect(page.getByTestId('operator-scope-notice')).toContainText(
    'limited to statutory operational metadata',
  );
  await expect(page.getByTestId('operator-scope-notice')).not.toContainText(
    'technically inaccessible',
  );
  await page.getByTestId('operator-step-up-password').fill('operator-pass-1234');
  await page.getByTestId('operator-step-up-submit').click();
  await expect(page.getByTestId('operator-overview-tab')).toBeVisible();
  for (const vp of VIEWPORTS) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await assertContainerFitsViewport(
      page,
      '[data-testid="operator-admin-page"]',
      `OperatorAdmin ${vp.label}`,
    );
    const navDirection = await page
      .getByTestId('operator-nav')
      .evaluate((el) => getComputedStyle(el).flexDirection);
    if (vp.width === 390) {
      expect(navDirection, 'Operator nav horizontal strip on 390px').toBe('row');
    } else {
      expect(navDirection, `Operator nav vertical rail at ${vp.label}`).toBe('column');
    }
    if (vp.width >= 1920) {
      const pageWidth = await page
        .getByTestId('operator-admin-page')
        .evaluate((el) => Math.round(el.getBoundingClientRect().width));
      expect(pageWidth, `OperatorAdmin 90rem wide width at ${vp.label}`).toBeGreaterThanOrEqual(
        1400,
      );
      expect(pageWidth, `OperatorAdmin <= 90rem at ${vp.label}`).toBeLessThanOrEqual(1441);
    }
  }

  // 6. Calm own-space `SpaceBadge` with zero defensive privacy popover.
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId('operator-back').click();
  await expect(topBar(page)).toBeVisible();
  await switchTo(page, 'My space');
  await hideSidebar(page);
  const badge = topBar(page).getByTestId('own-space-badge');
  await expect(badge).toBeVisible();
  await expect(badge).toHaveAttribute('data-own-space', '');
  await expect(page.getByTestId('own-space-privacy-popover')).toHaveCount(0);
});
