/**
 * Live end-to-end verification of the goals of a workspace against the real
 * PostgreSQL server and the production bundle:
 *
 * 1. A year's goal with a quarter's aligned under it, a key result kept by hand and one
 *    counting a board's cards done live, shown as a tree with weighted progress.
 * 2. A weekly check-in (light and three lines) posted from the composer lands at the
 *    top of the timeline, lights the goal, and draws the accessible sparkline.
 * 3. Three panes side by side at 1920×1080 and 2560×1440, two at 1280×800 (the
 *    check-ins under the goal), one over another on a 390×844 touch phone with the
 *    composer in a bottom sheet and every target at least 44px; no page scrolls sideways.
 * 4. Today asks quietly for the week's check-ins, and the goals' code is fetched only
 *    when the goals open.
 */
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

import { makeBoard, person, register, signedIn, signInOnPage, watchErrors } from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

async function send<T>(
  api: APIRequestContext,
  method: 'post' | 'patch',
  url: string,
  data: object,
): Promise<T> {
  const response = await api[method](url, { data });
  expect(response.ok(), `${url}: ${await response.text()}`).toBe(true);
  return (await response.json()) as T;
}

interface Seeded {
  workspaceId: string;
  yearId: string;
  quarterId: string;
}

/** A board with two of four cards done, and the two goals with their key results. */
async function seed(api: APIRequestContext): Promise<Seeded> {
  const made = await makeBoard(api, { title: 'Launch board' });
  const at = `/api/v1/w/${made.workspaceId}`;
  await send(api, 'patch', `${at}/containers/${made.boardId}`, {
    doneWhen: { propertyId: 'status', optionIds: [made.options.Done] },
  });
  for (const [index, status] of ['Done', 'Done', 'Doing', 'To do'].entries()) {
    await send(api, 'post', `${at}/boards/${made.boardId}/cards`, {
      title: `Card ${index}`,
      properties: { status: made.options[status] },
    });
  }
  const year = await send<{ goal: { id: string } }>(api, 'post', `${at}/goals`, {
    title: 'Grow the product',
    periodLabel: '2026',
  });
  const quarter = await send<{ goal: { id: string } }>(api, 'post', `${at}/goals`, {
    title: 'Ship the beta',
    periodLabel: '2026 Q4',
    parentGoalId: year.goal.id,
  });
  const krs = `${at}/goals/${quarter.goal.id}/key-results`;
  await send(api, 'post', krs, { title: 'Pages written', targetValue: 10, currentValue: 4 });
  await send(api, 'post', krs, {
    title: 'Launch cards done',
    targetValue: 4,
    sourceKind: 'board_cards_done',
    sourceContainerId: made.boardId,
  });
  return { workspaceId: made.workspaceId, yearId: year.goal.id, quarterId: quarter.goal.id };
}

async function noSidewaysScroll(page: Page): Promise<void> {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
}

/** What a finger presses under `testId` that is under 44px tall, named; none is the aim. */
async function smallTargets(page: Page, testId: string): Promise<string[]> {
  return page.getByTestId(testId).evaluate((root) =>
    [
      ...root.querySelectorAll<HTMLElement>(
        'a, button, select, input:not([type="radio"]), textarea, label:has(input[type="radio"])',
      ),
    ]
      .filter((one) => one.getClientRects().length > 0)
      .filter((one) => one.getBoundingClientRect().height < 44)
      .map(
        (one) =>
          `${one.getAttribute('aria-label') ?? (one.textContent.trim() || one.tagName)} (${one.getBoundingClientRect().height}px)`,
      ),
  );
}

async function box(page: Page, testId: string) {
  const found = await page.getByTestId(testId).first().boundingBox();
  if (!found) throw new Error(`${testId} is not on the page`);
  return found;
}

/** Verifies filtering keeps status counts & parent title, archive/unarchive works, and dialog restores focus. */
async function verifyFiltersArchiveAndFocus(page: Page): Promise<void> {
  const cards = page.getByTestId('goal-card');
  const detail = page.getByTestId('goal-detail');
  const atRiskPill = page.getByTestId('goals-pill').filter({ hasText: 'At risk' });
  const onTrackPill = page.getByTestId('goals-pill').filter({ hasText: 'On track' });

  await atRiskPill.click();
  await expect(cards).toHaveCount(1);
  await expect(onTrackPill).toContainText('1');
  await expect(detail.getByRole('link', { name: 'Grow the product' })).toBeVisible();
  await atRiskPill.click();
  await expect(cards).toHaveCount(2);

  await page.getByTestId('goals-period').selectOption('2026 Q4');
  await expect(cards).toHaveCount(1);
  await expect(detail.getByRole('link', { name: 'Grow the product' })).toBeVisible();
  await page.getByTestId('goals-period').selectOption('');
  await expect(cards).toHaveCount(2);

  await detail.getByRole('button', { name: 'Archive' }).click();
  await expect(page.getByTestId('checkin-archived-notice')).toBeVisible();
  await expect(page.getByTestId('checkin-composer')).toBeHidden();
  await page.getByTestId('goals-include-archived').click();
  await expect(cards.filter({ hasText: 'Ship the beta' })).toContainText('Archived');
  await detail.getByRole('button', { name: 'Unarchive' }).click();
  await expect(page.getByTestId('checkin-composer')).toBeVisible();
  await page.getByTestId('goals-include-archived').click();

  const newBtn = page.getByTestId('goals-new');
  await newBtn.focus();
  await newBtn.click();
  await expect(page.getByTestId('goal-form')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('goal-form')).toBeHidden();
  await expect(newBtn).toBeFocused();
}

test('goals: alignment tree, live key result, weekly check-in, panes at four sizes, Today', async ({
  page,
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('goals-29h');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const errors = watchErrors(page);
  const goalChunks: string[] = [];
  page.on('request', (request) => {
    if (/GoalsPage|GoalsWorkspace|goals-[0-9a-z_-]+\.js/i.test(request.url())) {
      goalChunks.push(request.url());
    }
  });
  const seeded = await seed(api);
  const goalsAt = `/w/${seeded.workspaceId}/goals`;

  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto('/today');
  await signInOnPage(page, owner);
  const chip = page.getByTestId('today-goal-checkins');
  await expect(chip).toHaveText('2 goal check-ins this week');
  expect(goalChunks, 'Today fetches none of the goals').toEqual([]);
  await chip.click();
  await expect(page).toHaveURL(new RegExp(`${goalsAt}$`));

  const cards = page.getByTestId('goal-card');
  await expect(cards).toHaveCount(2);
  await expect(cards.nth(0)).toContainText('Grow the product');
  await expect(cards.nth(1)).toHaveAttribute('data-depth', '1');
  await cards.nth(1).click();
  await expect(page).toHaveURL(new RegExp(`${goalsAt}/${seeded.quarterId}$`));
  const detail = page.getByTestId('goal-detail');
  await expect(detail.getByTestId('key-result')).toHaveCount(2);
  await expect(detail.getByTestId('key-result-live')).toBeVisible();
  await expect(detail.getByRole('link', { name: 'Launch board' })).toBeVisible();
  // (40% × 1 + 50% × 1) / 2.
  await expect(page.getByTestId('goal-detail-percent')).toHaveText('45% done');

  const composer = page.getByTestId('checkin-composer');
  await composer.getByLabel('At risk').check();
  await composer.getByTestId('checkin-progress').fill('Docs drafted');
  await composer.getByTestId('checkin-blockers').fill('Review queue');
  await composer.getByTestId('checkin-next').fill('Ship the RC');
  await composer.getByTestId('checkin-submit').click();
  const entries = page.getByTestId('checkin-entry');
  await expect(entries).toHaveCount(1);
  await expect(entries.first()).toContainText('Docs drafted');
  await expect(page.getByRole('img', { name: /last 1 check-ins: 45% to 45%/ })).toBeVisible();
  await verifyFiltersArchiveAndFocus(page);

  for (const size of [
    { width: 1920, height: 1080 },
    { width: 2560, height: 1440 },
  ]) {
    await page.setViewportSize(size);
    const [list, pane, checkins] = await Promise.all([
      box(page, 'goals-list'),
      box(page, 'goals-detail-pane'),
      box(page, 'checkin-timeline'),
    ]);
    expect(list.x + list.width).toBeLessThanOrEqual(pane.x);
    expect(pane.x + pane.width).toBeLessThanOrEqual(checkins.x);
    await noSidewaysScroll(page);
  }

  await page.setViewportSize({ width: 1280, height: 800 });
  const [list, pane, timeline] = await Promise.all([
    box(page, 'goals-list'),
    box(page, 'goals-detail-pane'),
    box(page, 'checkin-timeline'),
  ]);
  expect(list.x + list.width).toBeLessThanOrEqual(pane.x);
  expect(timeline.y).toBeGreaterThan(pane.y);
  expect(Math.abs(timeline.x - pane.x)).toBeLessThan(pane.width);
  await noSidewaysScroll(page);
  expect(errors).toEqual([]);

  // A phone: a finger's pointer, so the page takes the roomy density of touch.
  const phone = await browser.newContext({
    locale: 'en-US',
    timezoneId: 'UTC',
    baseURL: base,
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const mobile = await phone.newPage();
  const mobileErrors = watchErrors(mobile);
  await mobile.goto(`${goalsAt}/${seeded.quarterId}`);
  await signInOnPage(mobile, owner);
  await expect(mobile.locator('html')).toHaveAttribute('data-density', 'comfortable');
  await expect(mobile.getByTestId('goal-detail')).toBeVisible();
  await expect(mobile.getByTestId('goals-list')).toBeHidden();
  expect(await smallTargets(mobile, 'goals-page'), 'the goal on a phone').toEqual([]);
  await mobile.getByTestId('checkin-open').click();
  const sheet = mobile.getByTestId('bottom-sheet');
  await expect(sheet.getByTestId('checkin-composer')).toBeVisible();
  await expect
    .poll(() => smallTargets(mobile, 'bottom-sheet'), { message: 'the check-in sheet' })
    .toEqual([]);
  await sheet.getByRole('button', { name: 'Done' }).click();
  await expect(sheet).toBeHidden();
  await mobile.getByRole('button', { name: /All goals/ }).click();
  await expect(mobile.getByTestId('goals-list')).toBeVisible();
  expect(await smallTargets(mobile, 'goals-page'), 'the list on a phone').toEqual([]);
  await noSidewaysScroll(mobile);
  expect(mobileErrors).toEqual([]);
  await phone.close();
  await api.dispose();
});
