/**
 * Course personal progress & member summary, end to end on the in-memory backend:
 * - Toggling unit completion & retaking (incomplete) updates header bar, ARIA attributes,
 *   outline checkmarks (excluding chapters), and members dialog aggregate rates.
 * - Saving, editing, and clearing `lastPosition` preserves completion state.
 * - Unjoined open-course reader is asked by the course's banner alone until joining.
 * - Public shared course (`/shared/...`) renders zero progress UI and makes zero
 *   `/progress` or `/progress/summary` network requests.
 */
import { expect, test } from '@playwright/test';

import { WORKSPACE } from './address.ts';
import {
  addChapter,
  addUnit,
  createFirstUnit,
  hideTree,
  newCourse,
  seedCourse,
  serveSharedCourse,
  showTree,
  unitTree,
} from './course.support.ts';
import { barMenuLines, openApp, pressInBar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test.describe.configure({ mode: 'parallel', timeout: 90_000 });

test('tracks completion, retake, lastPosition, tree checkmarks (no chapter mark), and members dialog rates', async ({
  page,
}) => {
  await openApp(page);
  const courseId = await newCourse(page, 'Progress Course');

  // Empty 0-unit course shows 0% (0/0 units).
  await expect(page.getByTestId('course-empty')).toBeVisible();
  await showTree(page);
  await expect(page.getByTestId('course-progress-text')).toHaveText('0% (0/0 units)');
  const bar = page.getByTestId('course-progress-bar');
  await expect(bar).toHaveAttribute('aria-valuenow', '0');
  await expect(bar).toHaveAttribute('aria-valuemax', '0');

  // Add 1 chapter + 2 units.
  await addChapter(page, 'Module 1');
  await hideTree(page);
  await createFirstUnit(page, 'Unit One');

  await addUnit(page, 'Unit Two');

  // Add another enrolled member so the members dialog shows multiple learners.
  await page.evaluate(async (id) => {
    const dev = window.fvociDev;
    await dev.backend.addMember(id, dev.someoneElse().userId, 'viewer');
  }, courseId);

  // Header shows 0% (0/2 units); chapter has no progress icon; units have incomplete icons.
  await showTree(page);
  await expect(page.getByTestId('course-progress-text')).toHaveText('0% (0/2 units)');
  await expect(bar).toHaveAttribute('aria-valuemax', '2');
  const chapterRow = unitTree(page).locator('[role="treeitem"][aria-label="Module 1"]');
  await expect(chapterRow.getByTestId('unit-tree-progress')).toHaveCount(0);
  const unitTwoRow = unitTree(page).locator('[role="treeitem"][aria-label="Unit Two"]');
  await expect(unitTwoRow.getByTestId('unit-tree-progress')).toHaveAttribute(
    'data-completed',
    'false',
  );
  await hideTree(page);

  // Mark Unit Two complete -> button & header & tree update.
  const toggle = page.getByTestId('unit-complete-toggle');
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(toggle).toContainText('Completed');

  await showTree(page);
  await expect(page.getByTestId('course-progress-text')).toHaveText('50% (1/2 units)');
  await expect(bar).toHaveAttribute('aria-valuenow', '1');
  await expect(unitTwoRow.getByTestId('unit-tree-progress')).toHaveAttribute(
    'data-completed',
    'true',
  );
  await hideTree(page);

  // Save, edit, and clear lastPosition; verify completion stays intact.
  await page.getByTestId('unit-last-position-add').click();
  await page.getByTestId('unit-last-position-input').fill('12:30');
  await page.getByTestId('unit-last-position-save').click();
  await expect(page.getByTestId('unit-last-position-value')).toHaveText('12:30');

  await page.getByTestId('unit-last-position-value').click();
  await page.getByTestId('unit-last-position-input').fill('p.42');
  await page.getByTestId('unit-last-position-save').click();
  await expect(page.getByTestId('unit-last-position-value')).toHaveText('p.42');
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');

  // Toggle back to incomplete (retake): lastPosition stays preserved.
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('unit-last-position-value')).toHaveText('p.42');

  await showTree(page);
  await expect(page.getByTestId('course-progress-text')).toHaveText('0% (0/2 units)');
  await hideTree(page);

  // Clear lastPosition and re-complete.
  await page.getByTestId('unit-last-position-clear').click();
  await expect(page.getByTestId('unit-last-position-add')).toBeVisible();
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');

  // Share / Members dialog displays aggregate progress rates only.
  await hideTree(page);
  await pressInBar(page, 'share-course');
  const dialog = page.getByTestId('share-dialog');
  await expect(dialog).toBeVisible();
  const badges = dialog.getByTestId('member-course-progress');
  await expect(badges).toHaveCount(2);
  await expect
    .poll(async () => (await badges.allTextContents()).map((s) => s.trim()).sort())
    .toEqual(['0% (0/2 units)', '50% (1/2 units)']);
  await expect(dialog).not.toContainText('Unit Two');
});

test('keeps unjoined open-course reader read-only until joining, and isolates public shared links', async ({
  page,
}) => {
  await openApp(page);

  // Another user creates an open course with 2 units and completes 1 of them.
  const { courseId, unitIds } = await seedCourse(page, 'somebody', { title: 'Open Seminar' }, [
    { title: 'Reading 1' },
    { title: 'Reading 2' },
  ]);
  await page.evaluate(
    ([course = '', unit = '']) =>
      window.fvociDev.someoneElse().course.putUnitProgress(course, unit, {
        completed: true,
        lastPosition: 'private-note-99',
      }),
    [courseId, unitIds[0]],
  );

  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await expect(page.getByTestId('course-join')).toBeVisible();

  // Unjoined reader: asked by the banner alone, no toggle, no tree checkmarks, no private note.
  await expect(page.getByTestId('unit-complete-toggle')).toHaveCount(0);
  await expect(page.getByTestId('unit-progress-join-hint')).toHaveCount(0);
  await expect(page.getByTestId('unit-last-position-add')).toHaveCount(0);
  await expect(page.getByTestId('course-screen')).not.toContainText('private-note-99');

  await showTree(page);
  await expect(page.getByTestId('course-progress-join-hint')).toHaveCount(0);
  await expect(page.getByTestId('course-my-progress')).toHaveCount(0);
  await expect(unitTree(page).getByTestId('unit-tree-progress')).toHaveCount(0);

  // Unjoined reader can still inspect the Members dialog and see the creator's aggregate rate only.
  await hideTree(page);
  await pressInBar(page, 'share-course');
  const membersDialog = page.getByTestId('share-dialog');
  await expect(membersDialog.getByTestId('member-course-progress')).toHaveText(['50% (1/2 units)']);
  await expect(membersDialog).not.toContainText('private-note-99');
  await page.keyboard.press('Escape');
  await expect(membersDialog).toBeHidden();

  // Joining unlocks personal progress tracking.
  await page.getByTestId('course-join').getByRole('button').click();
  await expect(page.getByTestId('course-join')).toHaveCount(0);
  await expect(page.getByTestId('unit-complete-toggle')).toBeEnabled();
  await page.getByTestId('unit-complete-toggle').click();
  await expect(page.getByTestId('unit-complete-toggle')).toHaveAttribute('aria-pressed', 'true');
  await showTree(page);
  await expect(page.getByTestId('course-progress-text')).toHaveText('50% (1/2 units)');

  // Public shared course makes zero /progress or /progress/summary requests and renders no progress UI.
  const id = '01930000-0000-7000-8000-00000000bb01';
  const units = [{ id: '01930000-0000-7000-8000-00000000bb02', title: 'Public Lesson' }];
  const refused = await serveSharedCourse(page, { id, title: 'Public Study', units }, [
    '/progress',
  ]);

  await page.goto(`/shared/${id}?r=tok`);
  await expect(page.getByTestId('shared-course')).toBeVisible();
  await expect(page.getByTestId('unit-title')).toHaveText('Public Lesson');
  await expect(page.getByTestId('course-my-progress')).toHaveCount(0);
  await expect(page.getByTestId('unit-complete-toggle')).toHaveCount(0);
  await expect(page.getByTestId('unit-last-position')).toHaveCount(0);
  await expect(page.getByTestId('unit-tree-progress')).toHaveCount(0);
  expect(refused).toEqual([]);
});

test('a viewer of a course has its menu to save and print it, and nothing in it that changes it', async ({
  page,
}) => {
  await openApp(page);
  const seminar = { title: 'Read-only Seminar', visibility: 'private' } as const;
  const { courseId } = await seedCourse(page, 'somebody', seminar, [{ title: 'Reading 1' }]);
  await page.evaluate(async (id) => {
    const { backend, someoneElse } = window.fvociDev;
    await someoneElse().addMember(id, backend.userId, 'viewer');
  }, courseId);

  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await expect(page.getByTestId('course-screen')).toBeVisible();
  await expect(page.getByTestId('course-join')).toHaveCount(0);
  const menu = await barMenuLines(page, 'course-menu');
  expect(menu.actions).toEqual(expect.arrayContaining(['export', 'print']));
  for (const managing of ['edit-course', 'delete-course', 'add-meeting', 'add-exam']) {
    expect(menu.actions).not.toContain(managing);
  }
  if (!menu.narrow) {
    expect(
      menu.actions.filter((id) => !['export', 'export-markdown', 'print'].includes(id)),
    ).toEqual([]);
  }
});
