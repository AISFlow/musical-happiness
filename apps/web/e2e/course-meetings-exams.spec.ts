/**
 * Course study meetings, shared attendance, course exams, strictly personal
 * exam scores, erased-user tombstones, `meeting_upcoming` notification routing,
 * public-link isolation, and 390px mobile layout on the in-memory backend.
 */
import { expect, test, type Page } from '@playwright/test';

import type { MemoryBackend } from '../src/lib/state/memory/backend.ts';

import { WORKSPACE } from './address.ts';
import { hideTree, seedCourse, serveSharedCourse } from './course.support.ts';
import { type Dev, openApp, pressInBar } from './shell.support.ts';
import { goInside } from './wiki.support.ts';

test.describe.configure({ mode: 'parallel', timeout: 90_000 });

/** Presses a line of the course's menu in the top bar (closing the unit drawer on a phone). */
async function fromCourseMenu(
  page: Page,
  action: 'add-meeting' | 'add-exam' | 'edit-course' | 'delete-course',
): Promise<void> {
  await hideTree(page);
  await pressInBar(page, action);
}

/** What these tests ask of the page besides: which of the others, and what a server does by itself. */
interface MeetingDev extends Dev {
  someoneElse: (index?: number) => MemoryBackend;
  notifyUpcomingMeeting: (courseId: string, meetingId: string) => void;
  eraseUser: (userId: string) => void;
}

test('manages study meetings, shared attendance, exams, personal scores, tombstones, and meeting_upcoming notifications', async ({
  page,
}) => {
  await openApp(page);

  const { courseId, unitIds } = await seedCourse(
    page,
    'reader',
    { title: 'Operating Systems', minimumRole: 'viewer' },
    [{ title: 'Virtual Memory' }],
  );
  const ids = await page.evaluate(
    async ([course = '', unitId = '']) => {
      const { backend } = window.fvociDev;
      const { someoneElse } = window.fvociDev as MeetingDev;
      const [other, third] = [someoneElse(0), someoneElse(1)];
      await backend.addMember(course, other.userId, 'viewer');
      await backend.addMember(course, third.userId, 'viewer');
      return { courseId: course, unitId, meId: backend.userId, otherId: other.userId };
    },
    [courseId, unitIds[0]],
  );

  await goInside(page, `/w/${WORKSPACE}/courses/${ids.courseId}`);
  // No meeting and no exam yet: no tabs of them, and the course menu makes the first.
  await expect(page.getByTestId('course-screen')).toBeVisible();
  await expect(page.getByTestId('course-tabs')).toHaveCount(0);
  await fromCourseMenu(page, 'add-meeting');
  await expect(page.getByTestId('course-tab-meetings')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('course-tab-exams')).toHaveCount(0);
  await expect(page.getByTestId('meetings-empty')).toBeVisible();

  // Verify no horizontal overflow on narrow mobile viewports (390px).
  const meetingsOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
  );
  expect(meetingsOverflow).toBe(true);

  // Create a study meeting with linked unit, presenter, location URL, and notes.
  const meetingDialog = page.getByTestId('course-meeting-dialog');
  await expect(meetingDialog).toBeVisible();
  await meetingDialog.getByTestId('meeting-title-input').fill('Week 1 Study Session');
  await meetingDialog.getByTestId('meeting-date-input').fill('2026-12-01');
  await meetingDialog.getByTestId('meeting-time-input').fill('19:30');
  await meetingDialog.getByTestId('meeting-location-input').fill('https://meet.example.com/os-w1');
  await meetingDialog.getByTestId('meeting-presenter-select').selectOption(ids.otherId);
  await meetingDialog.getByTestId(`meeting-unit-option-${ids.unitId}`).check();
  await meetingDialog.getByTestId('meeting-notes-input').fill('Bring page table diagrams.');
  await meetingDialog.getByTestId('meeting-submit').click();
  await expect(meetingDialog).toBeHidden();

  const card = page.getByTestId('meeting-card').first();
  await expect(card.getByTestId('meeting-title')).toHaveText('Week 1 Study Session');
  await expect(card.getByTestId('meeting-location')).toContainText(
    'https://meet.example.com/os-w1',
  );
  await expect(card.getByTestId('meeting-notes')).toContainText('Bring page table diagrams.');
  await expect(card.getByTestId('meeting-unit-chip')).toContainText('Virtual Memory');

  const meetingId = (await card.getAttribute('data-meeting-id')) ?? '';
  expect(meetingId).not.toBe('');

  // Mark attendance for both self and other member.
  const myRow = card.locator(`[data-testid="attendance-row"][data-user-id="${ids.meId}"]`);
  const otherRow = card.locator(`[data-testid="attendance-row"][data-user-id="${ids.otherId}"]`);
  await myRow.getByTestId('attendance-btn-present').click();
  await expect(myRow.getByTestId('attendance-btn-present')).toHaveAttribute('aria-pressed', 'true');
  await otherRow.getByTestId('attendance-btn-late').click();
  await expect(otherRow.getByTestId('attendance-btn-late')).toHaveAttribute('aria-pressed', 'true');
  await expect(card.getByTestId('attendance-summary-present')).toContainText('1');
  await expect(card.getByTestId('attendance-summary-late')).toContainText('1');

  // Clicking the linked unit chip switches back to the Units tab and opens the unit.
  await card.getByTestId('meeting-unit-chip').click();
  await expect(page.getByTestId('course-tab-units')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('unit-title')).toHaveValue('Virtual Memory');

  // Keyboard tab switch among the tabs there are: ArrowRight -> Meetings tab.
  await page.getByTestId('course-tab-units').focus();
  await page.keyboard.press('ArrowRight');
  await expect(page.getByTestId('course-tab-meetings')).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByTestId('course-tab-units')).toHaveAttribute('aria-selected', 'true');

  // The course menu makes the first exam, on the Exams tab -> privacy notice is visible; record personal score.
  await fromCourseMenu(page, 'add-exam');
  await expect(page.getByTestId('course-exams-tab')).toBeVisible();
  await expect(page.getByTestId('exams-privacy-notice')).toBeVisible();

  const examDialog = page.getByTestId('course-exam-dialog');
  await examDialog.getByTestId('exam-title-input').fill('Midterm Exam');
  await examDialog.getByTestId('exam-date-input').fill('2026-12-10');
  await examDialog.getByTestId('exam-max-score-input').fill('100');
  await examDialog.getByTestId('exam-description-input').fill('Chapters 1 to 4.');
  await examDialog.getByTestId('exam-submit').click();
  await expect(examDialog).toBeHidden();

  const examCard = page.getByTestId('exam-card').first();
  await expect(examCard.getByTestId('exam-title')).toHaveText('Midterm Exam');
  await expect(examCard.getByTestId('exam-average')).toContainText('No scores yet');

  // Client validation rejects score > maxScore.
  await examCard.getByTestId('exam-my-score-input').fill('120');
  await examCard.getByTestId('exam-my-score-save').click();
  await expect(examCard.getByTestId('exam-my-score-error')).toBeVisible();

  // k-anonymity: with 1 other score + own score (2 total, only 1 other), average stays hidden!
  const examId = (await examCard.getAttribute('data-exam-id')) ?? '';
  const scoredBy = (index: number, score: number, note: string): Promise<unknown> =>
    page.evaluate(
      (by) =>
        (window.fvociDev as MeetingDev)
          .someoneElse(by.index)
          .course.exams.putMyScore(by.courseId, by.examId, { score: by.score, note: by.note }),
      { index, score, note, courseId, examId },
    );
  await scoredBy(0, 95, 'OTHER_SECRET_NOTE');
  await examCard.getByTestId('exam-my-score-input').fill('85');
  await examCard.getByTestId('exam-my-note-input').fill('Need more practice on TLBs');
  await examCard.getByTestId('exam-my-score-save').click();
  await expect(examCard.getByTestId('exam-my-score-saved')).toContainText('85 / 100');
  await expect(examCard.getByTestId('exam-average')).toContainText(
    'Shown once the results are published',
  );
  await expect(examCard.getByTestId('exam-score-count')).toContainText('2 submitted');
  await expect(examCard).not.toContainText('OTHER_SECRET_NOTE');

  // 3rd member submits score (90) -> now 2 other scores exist, so average (90 / 100) is shown!
  await scoredBy(1, 90, 'THIRD_SECRET_NOTE');
  await page.getByTestId('course-tab-meetings').click();
  await page.getByTestId('course-tab-exams').click();
  const refreshedCard = page.getByTestId('exam-card').first();
  await expect(refreshedCard.getByTestId('exam-average')).toContainText('90 / 100');
  await expect(refreshedCard.getByTestId('exam-score-count')).toContainText('3 submitted');
  // Who manages the course publishes the results from five scores on.
  await expect(refreshedCard.getByTestId('exam-results-published')).toHaveCount(0);
  await expect(refreshedCard.getByTestId('exam-publish')).toBeDisabled();
  await expect(refreshedCard.getByTestId('exam-results')).toContainText(
    'Can be published from 5 scores',
  );
  await expect(refreshedCard).not.toContainText('THIRD_SECRET_NOTE');

  // Trigger `meeting_upcoming` notification and click it from the bell -> opens Meetings tab & focuses meeting!
  await page.evaluate(
    ([course = '', meeting = '']) => {
      (window.fvociDev as MeetingDev).notifyUpcomingMeeting(course, meeting);
    },
    [courseId, meetingId],
  );

  // Open notifications bell (or mobile bar menu on narrow viewport).
  const bell = page.getByTestId('open-notifications');
  if (await bell.isVisible()) {
    await bell.click();
  } else {
    await page.getByTestId('top-bar').getByTestId('bar-menu').click();
    await page.getByRole('menuitem', { name: /^Notifications/ }).click();
  }
  const notifItem = page
    .getByTestId('notifications')
    .getByRole('link', { name: /Upcoming study meeting: Week 1 Study Session/ });
  await expect(notifItem).toBeVisible();
  await notifItem.click();

  await expect(page).toHaveURL(new RegExp(`tab=meetings&meeting=${meetingId}`));
  await expect(page.getByTestId('course-meetings-tab')).toBeVisible();
  await expect(
    page.locator(`[data-testid="meeting-card"][data-meeting-id="${meetingId}"]`),
  ).toHaveAttribute('data-focused', 'true');

  // Erasing the other user preserves meeting presenter & attendance as "Deleted user".
  await page.evaluate((uid) => {
    (window.fvociDev as MeetingDev).eraseUser(uid);
  }, ids.otherId);
  await goInside(page, `/w/${WORKSPACE}/courses/${ids.courseId}?tab=meetings`);
  const reloadedCard = page.getByTestId('meeting-card').first();
  await expect(reloadedCard.getByTestId('meeting-presenter')).toContainText('Deleted user');
  const tombstoneRow = reloadedCard.locator(
    `[data-testid="attendance-row"][data-user-id="${ids.otherId}"]`,
  );
  await expect(tombstoneRow.getByTestId('attendance-member-name')).toHaveText('Deleted user');
  await expect(tombstoneRow.getByTestId('attendance-readonly-status')).toHaveText('Late');
});

test('isolates unjoined open-course readers and strips all meetings/exams UI & requests on public links', async ({
  page,
}) => {
  await openApp(page);

  const algebra = { title: 'Open Linear Algebra', minimumRole: 'viewer' } as const;
  const { courseId } = await seedCourse(page, 'somebody', algebra, [{ title: 'Eigenvalues' }]);
  await page.evaluate(async (id) => {
    const { meetings, exams } = window.fvociDev.someoneElse().course;
    const startsAt = Date.UTC(2026, 11, 2, 14, 0, 0);
    await meetings.create(id, { title: 'Open Review', startsAt });
    const exam = await exams.create(id, { title: 'Quiz 1', maxScore: 20 });
    await exams.putMyScore(id, exam.id, { score: 18, note: 'PRIVATE_CREATOR_NOTE' });
  }, courseId);

  // Unjoined reader sees meetings read-only with no prompt of its own, and exams average without score input or creator's note.
  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}?tab=meetings`);
  await expect(page.getByTestId('meetings-join-hint')).toHaveCount(0);
  await expect(page.getByTestId('new-meeting')).toHaveCount(0);
  await expect(page.getByTestId('attendance-btn-present')).toHaveCount(0);

  await page.getByTestId('course-tab-exams').click();
  await expect(page.getByTestId('exams-join-hint')).toHaveCount(0);
  await expect(page.getByTestId('exam-my-score-panel')).toHaveCount(0);
  await expect(page.getByTestId('exam-average')).toContainText('No scores yet');
  await expect(page.getByTestId('exam-score-count')).toContainText('0 submitted');
  await expect(page.getByTestId('course-exams-tab')).not.toContainText('18 / 20');
  await expect(page.getByTestId('course-exams-tab')).not.toContainText('PRIVATE_CREATOR_NOTE');

  // Public shared link makes zero /meetings or /exams requests and shows zero tabs.
  const id = '01930000-0000-7000-8000-00000000dd01';
  const units = [{ id: '01930000-0000-7000-8000-00000000dd02', title: 'Public Unit' }];
  const shared = { id, title: 'Public Shared Course', units };
  const refused = await serveSharedCourse(page, shared, ['/meetings', '/exams']);

  await page.goto(`/shared/${id}?r=tok`);
  await expect(page.getByTestId('shared-course')).toBeVisible();
  await expect(page.getByTestId('unit-title')).toHaveText('Public Unit');
  await expect(page.getByTestId('course-tabs')).toHaveCount(0);
  await expect(page.getByTestId('course-meetings-tab')).toHaveCount(0);
  await expect(page.getByTestId('course-exams-tab')).toHaveCount(0);
  expect(refused).toEqual([]);
});

test('the first exam somebody else makes brings its tab as the reader comes back to the window', async ({
  page,
}) => {
  await openApp(page);
  const { courseId } = await seedCourse(page, 'reader', { title: 'Compilers' }, [
    { title: 'Parsing' },
  ]);
  await goInside(page, `/w/${WORKSPACE}/courses/${courseId}`);
  await expect(page.getByTestId('course-screen')).toBeVisible();
  await expect(page.getByTestId('course-tabs')).toHaveCount(0);

  // Made elsewhere (the server tells nobody of exams): no tab while the reader is away.
  await page.evaluate(async (id) => {
    await window.fvociDev.backend.course.exams.create(id, { title: 'Final', maxScore: 50 });
  }, courseId);
  await expect(page.getByTestId('course-tabs')).toHaveCount(0);

  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect(page.getByTestId('course-tab-exams')).toBeVisible();
  await expect(page.getByTestId('course-tab-units')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('course-tab-meetings')).toHaveCount(0);
});
