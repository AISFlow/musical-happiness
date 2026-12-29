/**
 * Course study schedules, unit study amounts, manual shared/personal
 * redistribution, personal planned dates, and "Today's learning" end to end
 * on the in-memory backend:
 * - Editor sets unit amounts (minutes/pages/problems) and saves a schedule with
 *   auto-assign; overdue units stay overdue (no automatic shifting) and show
 *   badges in the outline tree (chapters omitted).
 * - Enrolled learner adjusts & resets personal plannedDate and redistributes
 *   remaining incomplete units without affecting shared dates.
 * - "Today's learning" view opens from the sidebar button (without changing
 *   sidebar link count), shows overdue & today sections, navigates to units,
 *   and allows one-click completion.
 * - Public shared course (`/shared/...`) renders zero schedule UI and makes
 *   zero `/schedule` or `/learning/today` requests.
 */
import { expect, test, type Page } from '@playwright/test';

import { WORKSPACE } from './address.ts';
import {
  hideTree,
  ON_A_COURSE,
  seedCourse,
  serveSharedCourse,
  showTree,
  unitTree,
  utcDay,
} from './course.support.ts';
import { chooseFromMenu, openApp, showSidebar, sidebar, stageOf, strip } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test.describe.configure({ mode: 'parallel', timeout: 90_000 });
test.use({ timezoneId: 'UTC' });

async function openLearningToday(page: Page): Promise<void> {
  const stage = await stageOf(page);
  if (stage === 'medium' && (await strip(page).isVisible())) {
    await strip(page).getByTestId('strip-open-today-hub').click();
  } else {
    await showSidebar(page);
    await sidebar(page).getByTestId('open-today-hub').click();
  }
  await expect(page.getByTestId('today-hub-page')).toBeVisible();
  await page.getByTestId('today-tab-learning').click();
  await expect(page.getByTestId('learning-today-view')).toBeVisible();
}

test('configures amounts & schedule, preserves overdue units without auto-shift, redistributes personally, and uses Today’s learning', async ({
  page,
}) => {
  await openApp(page);

  const under = 'Foundations';
  const { courseId } = await seedCourse(page, 'reader', { title: 'Distributed Systems' }, [
    { kind: 'chapter', title: 'Foundations' },
    { title: 'Logical Clocks', under },
    { title: 'Raft Consensus', under, amount: 20, amountUnit: 'pages' },
    { title: 'Consistency Models', under, amount: 10, amountUnit: 'problems' },
  ]);

  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await expect(page.getByTestId('unit-title')).toHaveValue('Logical Clocks');

  // Nothing set: no schedule in the unit's head until its menu opens it.
  await expect(page.getByTestId('unit-schedule-controls')).toHaveCount(0);
  await chooseFromMenu(page, page.getByTestId('unit-menu'), 'schedule');
  // Editor sets study amount (45 min) on Logical Clocks.
  await expect(page.getByTestId('unit-amount-add')).toBeFocused();
  await page.getByTestId('unit-amount-add').click();
  await page.getByTestId('unit-amount-input').fill('45');
  await page.getByTestId('unit-amount-unit-select').selectOption('minutes');
  await page.getByTestId('unit-amount-save').click();
  await expect(page.getByTestId('unit-amount-value')).toHaveText('45 min');

  // Open Schedule dialog and configure a past-to-today range with all 7 days + autoAssign.
  await showTree(page);
  await page.getByTestId('open-course-schedule').click();
  const dialog = page.getByTestId('course-schedule-dialog');
  await expect(dialog).toBeVisible();

  const start = utcDay(-4);
  const today = utcDay(0);
  await dialog.getByTestId('schedule-start-date').fill(start);
  await dialog.getByTestId('schedule-target-date').fill(today);
  // Enable Sat and Sun so every day in the 5-day window is a study day.
  for (const key of ['sat', 'sun'] as const) {
    const btn = dialog.getByTestId(`schedule-day-${key}`);
    if ((await btn.getAttribute('aria-pressed')) === 'false') await btn.click();
  }
  await dialog.getByTestId('schedule-save').click();

  // Overdue units stay overdue with explicit no-auto-shift note inside the schedule dialog.
  await expect(dialog.getByTestId('schedule-dialog-overdue-count')).not.toHaveText('Overdue 0');
  await expect(dialog.getByTestId('course-schedule-no-auto-shift')).toBeVisible();
  await dialog.getByTestId('close-course-schedule').click();
  await expect(dialog).toBeHidden();

  // Chapter has no schedule badges; units show amount + date badges.
  const chapterRow = unitTree(page).locator('[role="treeitem"][aria-label="Foundations"]');
  await expect(chapterRow.getByTestId('unit-tree-amount')).toHaveCount(0);
  await expect(chapterRow.getByTestId('unit-tree-date')).toHaveCount(0);

  const unitOneRow = unitTree(page).locator('[role="treeitem"][aria-label="Logical Clocks"]');
  await expect(unitOneRow.getByTestId('unit-tree-amount')).toHaveText('45m');
  await expect(unitOneRow.getByTestId('unit-tree-date')).toHaveAttribute('data-overdue', 'true');
  await hideTree(page);

  // Set a personal plannedDate for Logical Clocks -> overrides overdue badge, then reset back.
  const futureDate = utcDay(3);
  await page.getByTestId('unit-my-date-input').fill(futureDate);
  await expect(page.getByTestId('unit-status-overdue')).toHaveCount(0);
  await page.getByTestId('unit-my-date-clear').click();
  await expect(page.getByTestId('unit-status-overdue')).toBeVisible();

  // Done: one line of what is set, which opens the controls again.
  await page.getByTestId('unit-schedule-done').click();
  const summary = page.getByTestId('unit-schedule-summary');
  await expect(summary).toContainText('45 min');
  await expect(summary).toBeFocused();
  await expect(page.getByTestId('unit-my-date-input')).toHaveCount(0);
  await expect(page.getByTestId('unit-status-overdue')).toBeVisible();

  // Open "Today's learning" from sidebar button (not a link) and verify overdue & today lists.
  await openLearningToday(page);
  await expect(page.getByTestId('learning-overdue-section')).toBeVisible();
  await expect(page.getByTestId('learning-overdue-hint')).toBeVisible();
  await expect(page.getByTestId('learning-overdue-item').first()).toContainText('Logical Clocks');

  // Complete an overdue unit directly from Today's learning.
  const beforeOverdue = await page.getByTestId('learning-overdue-item').count();
  await page
    .getByTestId('learning-overdue-item')
    .first()
    .getByTestId('learning-item-complete')
    .click();
  await expect(page.getByTestId('learning-overdue-item')).toHaveCount(beforeOverdue - 1);

  // Navigate to a remaining unit directly from Today's learning.
  const remainingItem = page
    .locator('[data-testid="learning-overdue-item"], [data-testid="learning-today-item"]')
    .first();
  await remainingItem.getByTestId('learning-item-title').click();
  await expect(page).toHaveURL(ON_A_COURSE);
  await expect(page.getByTestId('course-screen')).toBeVisible();

  // Redistribute remaining incomplete units personally (does not change shared dates).
  await showTree(page);
  await page.getByTestId('open-course-schedule').click();
  const redistDialog = page.getByTestId('course-schedule-dialog');
  await expect(redistDialog).toBeVisible();
  const nextWeek = utcDay(7);
  await redistDialog.getByTestId('schedule-target-date').fill(nextWeek);
  await redistDialog.getByTestId('redistribute-my-schedule').click();
  await expect(redistDialog.getByTestId('schedule-dialog-overdue-count')).toHaveText('Overdue 0');
  await redistDialog.getByTestId('close-course-schedule').click();
});

test('isolates unjoined open-course readers and strips all schedule UI/requests on public shared links', async ({
  page,
}) => {
  await openApp(page);

  const amount = { amount: 30, amountUnit: 'minutes' } as const;
  const { courseId, unitIds } = await seedCourse(
    page,
    'somebody',
    { title: 'Open Physics', minimumRole: 'viewer' },
    [{ title: 'Kinematics', ...amount, scheduledDate: utcDay(-3) }],
  );
  await page.evaluate(
    ([course = '', unit = '', plannedDate = '']) =>
      window.fvociDev.someoneElse().course.putUnitSchedule(course, unit, { plannedDate }),
    [courseId, unitIds[0], utcDay(5)],
  );

  // Unjoined reader sees shared date, never sees creator's personal date, and no prompt of its own.
  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await expect(page.getByTestId('course-join')).toBeVisible();
  await expect(page.getByTestId('unit-shared-date-text')).toContainText(utcDay(-3));
  await expect(page.getByTestId('unit-my-date-join-hint')).toHaveCount(0);
  await expect(page.getByTestId('unit-my-date-input')).toHaveCount(0);
  await expect(page.getByTestId('course-screen')).not.toContainText(utcDay(5));

  // Unjoined course does not appear in Today's learning.
  await openLearningToday(page);
  await expect(page.getByTestId('learning-today-empty')).toBeVisible();

  // Public shared course makes zero /schedule or /learning/today calls and shows zero schedule UI.
  const id = '01930000-0000-7000-8000-00000000cc01';
  const unit = { id: '01930000-0000-7000-8000-00000000cc02', title: 'Public Lesson' };
  const refused = await serveSharedCourse(
    page,
    { id, title: 'Public Course', units: [{ ...unit, ...amount, scheduledDate: utcDay(-2) }] },
    ['/schedule', '/learning/today'],
  );

  await page.goto(`/shared/${id}?r=tok`);
  await expect(page.getByTestId('shared-course')).toBeVisible();
  await expect(page.getByTestId('unit-title')).toHaveText('Public Lesson');
  await expect(page.getByTestId('course-schedule-panel')).toHaveCount(0);
  await expect(page.getByTestId('unit-schedule-controls')).toHaveCount(0);
  await expect(page.getByTestId('unit-tree-date')).toHaveCount(0);
  expect(refused).toEqual([]);
});

test('direct Today’s learning navigation syncs auto timeZone without closing the store', async ({
  page,
}) => {
  await openApp(page);

  await seedCourse(page, 'reader', { title: 'Direct Today Course' }, [
    { title: 'Missed Lecture', scheduledDate: utcDay(-2) },
    { title: 'Current Lecture', scheduledDate: utcDay(0) },
  ]);

  await goInside(page, `/w/${WORKSPACE}/learning/today`);
  await expect(page.getByTestId('learning-today-view')).toBeVisible();
  await expect(page.getByTestId('learning-overdue-item')).toHaveCount(1);
  await expect(page.getByTestId('learning-today-item')).toHaveCount(1);

  await page.getByTestId('learning-today-refresh').click();
  await expect(page.getByTestId('learning-overdue-item')).toHaveCount(1);

  await page
    .getByTestId('learning-overdue-item')
    .first()
    .getByTestId('learning-item-complete')
    .click();
  await expect(page.getByTestId('learning-overdue-item')).toHaveCount(0);
  await expect(page.getByTestId('learning-today-item')).toHaveCount(1);
});
