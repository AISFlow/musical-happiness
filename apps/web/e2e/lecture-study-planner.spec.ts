/**
 * Planning a course of online lectures end to end, on the backend in memory: an outline made
 * from a pasted syllabus, the pace of the lectures and the target date it makes against an
 * exam, the schedule tab with its days and files, and the lectures of today given another day.
 * Each on the wide and the narrow screens, where nothing is wider than the window.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Download, type Locator, type Page } from '@playwright/test';

import type { UnitDraft } from '../src/lib/state/course-types.ts';

import { WORKSPACE } from './address.ts';
import {
  ON_A_UNIT,
  seedCourse,
  serveSharedCourse,
  showTree,
  treeShape,
  utcDay,
} from './course.support.ts';
import { clipboardPermissions, engineOf } from './keyboard.support.ts';
import { atRest, openApp, showSidebar, sidebar, stageOf, strip } from './shell.support.ts';
import { overflowOf, smallTargets } from './trip.support.ts';
import { goInside } from './wiki.support.ts';

test.describe.configure({ mode: 'parallel', timeout: 90_000 });
test.use({ timezoneId: 'UTC', locale: 'ko-KR' });

const SYLLABUS = `[1단원] 함수의 극한
01강 극한의 뜻 (58분)
02강 극한의 계산 1:15:00
맛보기 안내
[2단원] 미분
03강 미분계수 42분
04강 기출 20문항`;

type Lecture = UnitDraft & { title: string; under?: string };
const lecture = (title: string, amount: number, day: number): Lecture => ({
  title,
  under: '1단원',
  amount,
  amountUnit: 'minutes',
  scheduledDate: utcDay(day),
});
/** An overdue lecture, one for today and one for later: 210 minutes. */
const LECTURES: Lecture[] = [
  { kind: 'chapter', title: '1단원' },
  lecture('01강 극한', 70, -2),
  lecture('02강 연속', 98, 0),
  lecture('03강 미분', 42, 6),
];

async function openCourse(page: Page, units: Lecture[], tab = ''): Promise<string> {
  await openApp(page);
  const { courseId } = await seedCourse(page, 'reader', { title: '수학 I' }, units);
  await page.evaluate(
    async ({ id, exams }) => {
      for (const [title, examDate] of exams) {
        await window.fvociDev.backend.course.exams.create(id, { title, examDate, maxScore: 100 });
      }
    },
    {
      id: courseId,
      exams:
        units.length > 0
          ? ([
              ['6월 모의평가', utcDay(10)],
              ['수능', utcDay(142)],
            ] as const)
          : [],
    },
  );
  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}${tab}`);
  return courseId;
}

/** Nothing sticks out of the window or of `part`, and a finger finds all of it. */
async function fits(page: Page, part: string): Promise<void> {
  await expect(page.getByTestId(part)).toBeVisible();
  await atRest(page.getByTestId(part));
  expect(await overflowOf(page)).toBeLessThanOrEqual(0);
  const inside = page.getByTestId(part);
  expect(await inside.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);
  if ((await stageOf(page)) !== 'compact') return;
  // Asked again until it holds: a dialog that has yet to grow to its size has smaller ones.
  await expect.poll(() => smallTargets(page, part)).toEqual([]);
}

async function textOf(download: Download): Promise<string> {
  const path = test.info().outputPath(download.suggestedFilename());
  await download.saveAs(path);
  return readFile(path, 'utf8');
}

async function openLearning(page: Page): Promise<void> {
  if ((await stageOf(page)) === 'medium' && (await strip(page).isVisible())) {
    await strip(page).getByTestId('strip-open-today-hub').click();
  } else {
    await showSidebar(page);
    await sidebar(page).getByTestId('open-today-hub').click();
  }
  await page.getByTestId('today-tab-learning').click();
}

const lectureRow = (page: Page, title: string): Locator =>
  page.getByTestId('plan-lecture').filter({ hasText: title });
const dayOf = (page: Page, date: string): Locator =>
  page.locator(`[data-testid="plan-day"][data-date="${date}"]`);

test('makes the outline of an empty course from a pasted syllabus', async ({ page }) => {
  await openCourse(page, []);
  await page.getByTestId('course-screen').getByTestId('bulk-add-lectures').last().click();
  const dialog = page.getByTestId('bulk-lecture-dialog');
  await dialog.getByTestId('bulk-default-minutes').fill('10');
  await dialog.getByTestId('bulk-syllabus').fill(SYLLABUS);
  await expect(dialog.getByTestId('bulk-totals')).toHaveText(
    '장 2개 · 강의 5개 · 총 시간 3시간 5분',
  );
  await fits(page, 'bulk-lecture-dialog');

  // The list is what is made: a title and a length put right, and a line taken out.
  await dialog.getByTestId('bulk-item-title').nth(1).fill('01강 극한이란');
  await dialog.getByTestId('bulk-item-amount').first().fill('60');
  await dialog.getByTestId('bulk-item').nth(3).getByTestId('bulk-item-remove').click();
  await expect(dialog.getByTestId('bulk-totals')).toHaveText(
    '장 2개 · 강의 4개 · 총 시간 2시간 57분',
  );
  await dialog.getByTestId('bulk-submit').click();
  await expect(dialog).toBeHidden();

  // The first lecture opens once the dialog is away, and its tree has them in order.
  await expect(page).toHaveURL(ON_A_UNIT);
  await expect(page.getByTestId('unit-title')).toHaveValue('01강 극한이란');
  await showTree(page);
  await page.getByRole('treeitem', { name: '[2단원] 미분' }).press('ArrowRight');
  await expect
    .poll(() => treeShape(page))
    .toEqual([
      '[1단원] 함수의 극한',
      '  01강 극한이란',
      '  02강 극한의 계산',
      '[2단원] 미분',
      '  03강 미분계수',
      '  04강 기출',
    ]);

  // From the tree, a series into a chapter there is.
  await page.getByTestId('unit-tree-panel').getByTestId('bulk-add-lectures').click();
  await dialog.getByTestId('bulk-mode-series').click();
  await dialog.getByTestId('bulk-series-from').fill('5');
  await dialog.getByTestId('bulk-series-to').fill('155');
  await expect(dialog.getByTestId('bulk-too-many')).toBeVisible();
  await expect(dialog.getByTestId('bulk-submit')).toBeDisabled();
  await dialog.getByTestId('bulk-series-to').fill('6');
  await dialog.getByTestId('bulk-series-name').fill('심화');
  await dialog.getByTestId('bulk-series-chapter').selectOption({ label: '[2단원] 미분' });
  await fits(page, 'bulk-lecture-dialog');
  await dialog.getByTestId('bulk-submit').click();
  await expect(dialog).toBeHidden();
  await showTree(page);
  await expect
    .poll(async () => (await treeShape(page)).slice(-3))
    .toEqual(['  04강 기출', '  심화 05강', '  심화 06강']);
});

test('leaves the course by one step back after making its outline', async ({ page }) => {
  await openApp(page);
  const { courseId } = await seedCourse(page, 'reader', { title: '수학 I' }, []);
  const before = page.url();
  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await page.getByTestId('course-screen').getByTestId('bulk-add-lectures').last().click();
  await page.getByTestId('bulk-syllabus').fill(SYLLABUS);
  await page.getByTestId('bulk-submit').click();
  await expect(page.getByTestId('bulk-lecture-dialog')).toBeHidden();
  await expect(page).toHaveURL(ON_A_UNIT);
  await page.goBack();
  await expect(page).toHaveURL(before);
  await expect(page.getByTestId('bulk-lecture-dialog')).toHaveCount(0);
});

test('works out the pace and the target date against an exam, and previews what moves', async ({
  page,
}) => {
  await openCourse(page, LECTURES);
  await showTree(page);
  await page.getByTestId('open-course-schedule').click();
  const dialog = page.getByTestId('course-schedule-dialog');
  await dialog.getByTestId('schedule-start-date').fill(utcDay(0));
  await dialog.getByTestId('schedule-target-date').fill(utcDay(13));
  for (const key of ['sat', 'sun']) await dialog.getByTestId(`schedule-day-${key}`).click();
  await expect(dialog.getByTestId('pace-days')).toContainText('14');
  await expect(dialog.getByTestId('pace-exam').first()).toHaveText('6월 모의평가보다 3일 늦음');
  await expect(dialog.getByTestId('pace-exam').first()).toHaveAttribute('data-late', 'true');

  await dialog.getByTestId('lecture-speed').selectOption('1.4');
  await expect(dialog.getByTestId('pace-runtime')).toContainText('3시간 30분');
  await expect(dialog.getByTestId('pace-runtime')).toContainText('2시간 30분');
  await dialog.getByTestId('lecture-buffer').selectOption('30');
  await expect(dialog.getByTestId('pace-runtime')).toContainText('4시간');

  // No two of the lectures fit an hour, and none is parted: three days for the three.
  await dialog.getByTestId('pace-goal-kind').selectOption('minutes');
  await dialog.getByTestId('pace-goal-per-day').fill('60');
  await expect(dialog.getByTestId('pace-goal-date')).toContainText(utcDay(2));
  await dialog.getByTestId('pace-goal-apply').click();
  await expect(dialog.getByTestId('schedule-target-date')).toHaveValue(utcDay(2));
  await expect(dialog.getByTestId('pace-exam').first()).toHaveText('6월 모의평가 8일 전 완강');
  await fits(page, 'course-schedule-dialog');

  // What a press would do is told before it; until then the overdue lecture stays where it is.
  await expect(dialog.getByTestId('redistribute-moved-mine')).toContainText('3');
  await expect(dialog.getByTestId('redistribute-now-mine')).toContainText(utcDay(-2));
  await expect(dialog.getByTestId('redistribute-after-mine')).toContainText(utcDay(0));
  await expect(dialog.getByTestId('schedule-dialog-overdue-count')).toContainText('1');
  await dialog.getByTestId('redistribute-my-schedule').click();
  await expect(dialog.getByTestId('schedule-dialog-overdue-count')).toContainText('0');
  // What was told is what was done: dealt out again, no lecture has another day.
  await expect(dialog.getByTestId('redistribute-preview-mine')).toHaveText(
    '날짜가 바뀌는 단원이 없습니다.',
  );
  await expect(dialog.getByTestId('redistribute-moved-shared')).toContainText('3');
});

test('shows the days of the course in a tab, moves a lecture for its reader and takes the plan along', async ({
  page,
}) => {
  await page.context().grantPermissions(clipboardPermissions(engineOf(page) ?? ''));
  await openCourse(page, LECTURES);
  await showTree(page);
  await page.getByTestId('open-course-schedule-tab').click();
  await expect(page).toHaveURL(/\?tab=schedule$/);
  await expect(page.getByTestId('course-tab-schedule')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('plan-exam')).toHaveText(['D-10 6월 모의평가', 'D-142 수능']);
  await expect(dayOf(page, utcDay(10)).getByTestId('plan-day-exam')).toContainText('6월 모의평가');
  await fits(page, 'course-schedule-tab');

  await page.getByTestId('lecture-speed').selectOption('1.4');
  await expect(dayOf(page, utcDay(0)).getByTestId('plan-day-load')).toContainText(
    '1시간 38분 (1.4x 실소요 1시간 10분)',
  );
  await lectureRow(page, '01강 극한').getByTestId('plan-to-today').click();
  await expect(dayOf(page, utcDay(0)).getByTestId('plan-lecture')).toHaveCount(2);
  await expect(lectureRow(page, '01강 극한').getByTestId('plan-lecture-title')).toBeFocused();
  await lectureRow(page, '03강 미분').getByTestId('plan-next-day').click();
  await expect(dayOf(page, utcDay(7)).getByTestId('plan-lecture')).toHaveCount(1);
  await lectureRow(page, '02강 연속').getByTestId('plan-lecture-complete').click();
  await expect(lectureRow(page, '02강 연속')).toHaveAttribute('data-completed', 'true');

  const compact = (date: string): string => date.replaceAll('-', '');
  await page.getByTestId('plan-export-incomplete').click();
  const calendar = page.waitForEvent('download');
  await page.getByTestId('plan-export-ics').click();
  const ics = await calendar.then(textOf);
  expect((await calendar).suggestedFilename()).toMatch(/\.ics$/);
  expect(ics.match(/^DTSTART;VALUE=DATE:\d+/gm)).toEqual([
    `DTSTART;VALUE=DATE:${compact(utcDay(0))}`,
    `DTSTART;VALUE=DATE:${compact(utcDay(7))}`,
  ]);
  expect(ics.replaceAll('\r\n ', '')).toMatch(/DESCRIPTION:수학 I\\n.*1단원\\n.*실소요 50분/);
  await page.getByTestId('plan-export-incomplete').click();

  await page.getByTestId('plan-copy-markdown').click();
  await expect(page.getByTestId('plan-copy-markdown')).toHaveText('복사됨');
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied).toContain('- [ ] 1단원 / 01강 극한');
  expect(copied).toContain('- [x] 1단원 / 02강 연속');
  expect(copied).toContain('**D-10** 6월 모의평가');
  const planner = page.waitForEvent('download');
  await page.getByTestId('plan-download-markdown').click();
  expect(await planner.then(textOf)).toBe(copied);

  // A title opens its lecture, and "back" is the schedule again.
  await lectureRow(page, '03강 미분').getByTestId('plan-lecture-title').click();
  await expect(page.getByTestId('unit-title')).toHaveValue('03강 미분');
  await page.goBack();
  await expect(page.getByTestId('course-schedule-tab')).toBeVisible();
});

test('gives a lecture the day typed once it is entered, and stays on the tab without its unit', async ({
  page,
}) => {
  const courseId = await openCourse(page, LECTURES);
  await expect(page.getByTestId('unit-title')).toHaveValue('01강 극한');
  await showTree(page);
  await page.getByTestId('open-course-schedule-tab').click();
  await expect(page.getByTestId('course-tab-schedule-count')).toHaveText('3');
  const date = lectureRow(page, '03강 미분').getByTestId('plan-my-date');
  await date.fill(utcDay(3));
  await expect(dayOf(page, utcDay(6)).getByTestId('plan-lecture')).toHaveCount(1);
  await date.press('Enter');
  await expect(dayOf(page, utcDay(3)).getByTestId('plan-lecture-title')).toHaveText('03강 미분');
  await expect(lectureRow(page, '03강 미분').getByTestId('plan-lecture-title')).toBeFocused();

  // The unit that was open behind the tab is deleted.
  await page.evaluate(async (id) => {
    const { course } = window.fvociDev.backend;
    const first = (await course.units(id)).find((unit) => unit.title === '01강 극한');
    if (first) await course.deleteUnit(id, first.id);
  }, courseId);
  await expect(lectureRow(page, '01강 극한')).toHaveCount(0);
  await expect(page).toHaveURL(/\?tab=schedule$/);
  await expect(page.getByTestId('course-tab-schedule-count')).toHaveText('2');
  await expect(page.getByTestId('course-schedule-tab')).toBeVisible();
});

test('goes on to the next day at midnight, and counts no lecture where none has a day', async ({
  page,
}) => {
  await page.clock.install({ time: new Date(`${utcDay(0)}T12:00:00Z`) });
  const courseId = await openCourse(page, LECTURES, '?tab=schedule');
  await expect(page.getByTestId('plan-exam').first()).toHaveText('D-10 6월 모의평가');
  await page.clock.fastForward('13:00:00');
  await expect(page.getByTestId('plan-exam').first()).toHaveText('D-9 6월 모의평가');
  await lectureRow(page, '01강 극한').getByTestId('plan-to-today').click();
  await expect(dayOf(page, utcDay(1)).getByTestId('plan-lecture-title')).toHaveText('01강 극한');

  await page.evaluate(
    async ({ id, startDate, targetDate }) => {
      const { course } = window.fvociDev.backend;
      await course.putSchedule(id, { startDate, targetDate, studyDays: 127, autoAssign: false });
      // A chapter takes its lectures with it, and the course is told of that.
      const top = (await course.units(id)).filter((unit) => unit.parentId === '');
      for (const unit of top) await course.deleteUnit(id, unit.id);
    },
    { id: courseId, startDate: utcDay(0), targetDate: utcDay(9) },
  );
  await page.getByTestId('course-tab-units').click();
  await page.getByTestId('course-tab-schedule').click();
  await expect(page.getByTestId('plan-no-units')).toBeVisible();
  await expect(page.getByTestId('course-tab-schedule-count')).toHaveCount(0);
});

test('pulls an overdue lecture to today, and tells the day at the speed it is played', async ({
  page,
}) => {
  await openCourse(page, LECTURES);
  await openLearning(page);
  const amounts = page.getByTestId('learning-pace-amounts');
  await expect(amounts).toHaveText('학습량: 168분');
  await page.getByTestId('lecture-speed').selectOption('1.4');
  await expect(amounts).toHaveText('학습량: 168분 (1.4x 120분)');
  await fits(page, 'learning-today-view');

  await page.getByTestId('learning-overdue-item').getByTestId('learning-item-move-0').click();
  await expect(page.getByTestId('learning-overdue-item')).toHaveCount(0);
  await expect(page.getByTestId('learning-today-item')).toHaveCount(2);
  const pulled = page.getByTestId('learning-today-item').filter({ hasText: '01강 극한' });
  await expect(pulled.getByTestId('learning-item-complete')).toBeFocused();
  const second = page.getByTestId('learning-today-item').filter({ hasText: '02강 연속' });
  await second.getByTestId('learning-item-move-3').click();
  await expect(second).toHaveCount(0);
  await expect(amounts).toHaveText('학습량: 70분 (1.4x 50분)');

  await page.getByTestId('learning-course-schedule').click();
  await expect(page).toHaveURL(/\/courses\/[^/?]+\?tab=schedule$/);
  await expect(dayOf(page, utcDay(3)).getByTestId('plan-lecture-title')).toHaveText('02강 연속');
});

test('has nothing of a schedule on a public link', async ({ page }) => {
  const id = '01930000-0000-7000-8000-0000000000aa';
  const unit = {
    kind: 'unit' as const,
    scheduledDate: utcDay(-2),
    id: '01930000-0000-7000-8000-0000000000ab',
    title: '01강 극한',
  };
  const refused = await serveSharedCourse(page, { id, title: '수학 I', units: [unit] }, [
    '/schedule',
    '/exams',
  ]);
  await page.goto(`/shared/${id}?r=token&tab=schedule`);
  await expect(page.getByTestId('shared-course')).toBeVisible();
  await expect(page.getByTestId('unit-title')).toHaveText('01강 극한');
  for (const part of ['course-tabs', 'course-schedule-tab', 'open-course-schedule-tab']) {
    await expect(page.getByTestId(part)).toHaveCount(0);
  }
  await expect(page.getByTestId('bulk-add-lectures')).toHaveCount(0);
  expect(refused).toEqual([]);
});

test.describe('on a phone of 390 by 844', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test('fits each screen, with room for a finger', async ({ page }) => {
    await openCourse(page, LECTURES);
    await showTree(page);
    await page.getByTestId('unit-tree-panel').getByTestId('bulk-add-lectures').click();
    const bulk = page.getByTestId('bulk-lecture-dialog');
    await bulk
      .getByTestId('bulk-syllabus')
      .fill(`${SYLLABUS}\n05강 ${'아주긴제목'.repeat(20)} 10분`);
    await fits(page, 'bulk-lecture-dialog');
    await bulk.getByTestId('bulk-syllabus').fill('');
    for (const mode of ['series', 'preset']) {
      await bulk.getByTestId(`bulk-mode-${mode}`).click();
      if (mode === 'preset') await bulk.getByTestId('bulk-preset-mock').click();
      await expect(bulk.getByTestId('bulk-item').first()).toBeVisible();
      await fits(page, 'bulk-lecture-dialog');
    }
    await bulk.getByTestId('bulk-syllabus').fill('');
    await bulk.getByTestId('close-bulk-lectures').click();
    await expect(bulk).toBeHidden();

    await showTree(page);
    await page.getByTestId('open-course-schedule').click();
    const dialog = page.getByTestId('course-schedule-dialog');
    await dialog.getByTestId('schedule-start-date').fill(utcDay(0));
    await dialog.getByTestId('schedule-target-date').fill(utcDay(13));
    await expect(dialog.getByTestId('redistribute-preview-shared')).toBeVisible();
    await expect(dialog.getByTestId('pace-exam')).toHaveCount(2);
    await fits(page, 'course-schedule-dialog');
    await dialog.getByTestId('close-course-schedule').click();
    await expect(dialog).toBeHidden();

    await showTree(page);
    await page.getByTestId('open-course-schedule-tab').click();
    await fits(page, 'course-schedule-tab');
    await openLearning(page);
    await page.getByTestId('lecture-speed').selectOption('1.4');
    await fits(page, 'learning-today-view');
  });
});
