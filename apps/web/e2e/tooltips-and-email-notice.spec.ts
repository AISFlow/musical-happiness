/**
 * Styled bottom tooltips across top-bar `IconButton` controls, view-header
 * tools, and popover/menu trigger suppression.
 */
import { expect, test } from '@playwright/test';

test.describe('styled bottom tooltips', () => {
  test('renders bottom tooltips strictly below hovered top-bar and view-header controls without native title', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'hover tooltips apply to desktop pointer');
    await page.goto('/');
    await expect(page.getByTestId('view-header')).toBeVisible();

    const search = page.getByTestId('open-search');
    await expect(search).toBeVisible();
    await expect(search).not.toHaveAttribute('title');
    await search.hover();

    const openTooltip = page.locator(
      '[data-slot="tooltip-content"][data-side="bottom"]:not([data-state="closed"])',
    );
    await expect(openTooltip).toBeVisible();
    await expect(openTooltip).toContainText('Search');
    const [searchBox, searchTipBox] = await Promise.all([
      search.boundingBox(),
      openTooltip.boundingBox(),
    ]);
    expect(searchBox).not.toBeNull();
    expect(searchTipBox).not.toBeNull();
    if (searchBox && searchTipBox) {
      expect(searchTipBox.y).toBeGreaterThanOrEqual(searchBox.y + searchBox.height - 2);
    }

    const filter = page.locator('[data-testid="view-header"] [data-tool="filter"]');
    await expect(filter).toBeVisible();
    await expect(filter).not.toHaveAttribute('title');
    await filter.hover();
    await expect(openTooltip).toBeVisible();
    await expect(openTooltip).toContainText('Filter');
    const [filterBox, filterTipBox] = await Promise.all([
      filter.boundingBox(),
      openTooltip.boundingBox(),
    ]);
    expect(filterBox).not.toBeNull();
    expect(filterTipBox).not.toBeNull();
    if (filterBox && filterTipBox) {
      expect(filterTipBox.y).toBeGreaterThanOrEqual(filterBox.y + filterBox.height - 2);
    }
  });

  test('hides tooltip when opening an ActionMenu or Popover from an IconButton or header tool', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'desktop', 'hover tooltips apply to desktop pointer');
    await page.goto('/');
    await expect(page.getByTestId('view-header')).toBeVisible();

    const allTooltips = page.locator('[data-slot="tooltip-content"]');
    const openTooltip = page.locator('[data-slot="tooltip-content"]:not([data-state="closed"])');

    // ActionMenu opened from an IconButton (`[data-tool="more"]`) hides the tooltip.
    const more = page.locator('[data-testid="view-header"] [data-tool="more"]');
    await expect(more).toBeVisible();
    await more.hover();
    await expect(openTooltip).toBeVisible();
    await more.click();
    await expect(page.getByRole('menu')).toBeVisible();
    await expect(allTooltips).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);

    // Popover opened from a view-header tool (`[data-tool="filter"]`) suppresses hover tooltips while open.
    const filter = page.locator('[data-testid="view-header"] [data-tool="filter"]');
    await filter.hover();
    await expect(openTooltip).toBeVisible();
    await expect(openTooltip).toContainText('Filter');
    await filter.click();
    await expect(page.getByTestId('filter-editor')).toBeVisible();
    await expect(allTooltips).toHaveCount(0);
    // Pointed at anew, for longer than a tooltip waits, on a clock the test turns.
    await page.mouse.move(0, 0);
    await page.clock.install();
    await filter.hover({ force: true });
    await page.clock.runFor(300);
    await expect(allTooltips).toHaveCount(0);
  });
});
