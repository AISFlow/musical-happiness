/**
 * How the stories of the study planner are opened (`onReady` of the shell), and what they ask of
 * it once it is there (`play`): the plan of a course day by day, dealing out anew what is left of
 * it, and adding many lectures at once.
 */
import { expect, waitFor } from 'storybook/test';

import { clickTrigger, reveal, storyLocale, typeInto } from './actions.ts';
import { bi } from './ids.ts';
import {
  SCREEN_TIMEOUT,
  waitForScreenReady,
  waitForSelector,
  waitForTestId,
  type Played,
} from './wait.ts';

const byId = (testId: string): string => `[data-testid="${testId}"]`;

/** Leaves the lectures already heard off the plan: it begins with the one left overdue. */
export async function hideHeardLectures(root: HTMLElement, signal: AbortSignal): Promise<void> {
  await waitForSelector(root, byId('plan-lecture'), signal);
  await clickTrigger(root, byId('plan-show-completed'), signal);
}

/** The days ahead at the learner's pace, the exams they lead to, and where a lecture was left. */
export async function readsPlan({ canvasElement }: Played): Promise<void> {
  await waitForScreenReady(canvasElement);
  const plan = await waitForTestId(canvasElement, 'course-schedule-tab');
  const textsOf = (testId: string): string[] =>
    [...plan.querySelectorAll(byId(testId))].map((one) =>
      one.textContent.replace(/\s+/g, ' ').trim(),
    );
  const locale = storyLocale();
  await waitFor(
    async () => {
      await expect(textsOf('plan-exam')).toEqual([
        bi(locale, 'D-6 CSAT', 'D-6 수능'),
        bi(locale, 'D-25 School finals', 'D-25 2학기 기말고사(내신)'),
      ]);
      // Three of the ten lectures are heard, and off the plan.
      await expect(plan.querySelectorAll('[data-completed="false"]').length).toBe(7);
      await expect(plan.querySelector('[data-completed="true"]')).toBeNull();
      // What a screen reader is told before the place in the recording is not compared.
      const places = textsOf('plan-lecture-position').map((text) => text.split(' ').at(-1));
      await expect(places).toEqual(['24:15', '12:40']);
    },
    { timeout: SCREEN_TIMEOUT },
  );
  const speed = await waitForSelector<HTMLSelectElement>(plan, byId('lecture-speed'));
  await expect(speed.selectedOptions[0]?.textContent.trim()).toBe('1.4x');
  await expect(textsOf('plan-runtime')[0]).toContain('1.4x');
}

/** The dialog that deals the lectures left out anew, at what it says of before and after. */
export async function openRedistribution(root: HTMLElement, signal: AbortSignal): Promise<void> {
  await clickTrigger(root, byId('plan-setup'), signal);
  const moved = await waitForSelector(document, byId('redistribute-preview-mine'), signal);
  reveal(moved);
}

/** Told and not done: the days before and after differ, and the plan under it is as it was. */
export async function readsRedistribution({ canvasElement }: Played): Promise<void> {
  await waitForScreenReady(canvasElement);
  const dialog = await waitForTestId(document, 'course-schedule-dialog');
  const pacing = await waitForTestId(dialog, 'schedule-pacing-card');
  await expect(await waitForTestId(pacing, 'pace-runtime')).toHaveTextContent('1.4x');
  const buffer = await waitForSelector<HTMLSelectElement>(pacing, byId('lecture-buffer'));
  await expect(buffer.selectedOptions[0]?.textContent.trim()).toBe(
    bi(storyLocale(), '15m', '15분'),
  );
  await expect(pacing.querySelectorAll(byId('pace-exam')).length).toBe(2);
  const now = await waitForTestId(dialog, 'redistribute-now-mine');
  const after = await waitForTestId(dialog, 'redistribute-after-mine');
  await expect(now).toHaveTextContent('2026-11-12');
  await expect(after).toHaveTextContent('2026-11-13');
  await expect(after).toHaveTextContent('2026-11-18');
  await waitForSelector(canvasElement, `[data-date="2026-11-12"] ${byId('plan-lecture')}`);
}

/** A syllabus as a lecture site lists it: chapters, numbered lectures, and how long each is. */
const SYLLABUS = {
  en: [
    'Part 1 Final mock papers',
    'Lecture 11. Mock paper 1: Korean 58:20',
    'Lecture 12. Mock paper 1: Math 1:12:05',
    'Lecture 13. Mock paper 1: English 45 min',
    'Part 2 The day before',
    'Lecture 14. Formulas to carry in 32:40',
    'Lecture 15. Listening warm-up 25 questions',
    'Lecture 16. Eighty minutes of Korean, planned 18 min',
  ],
  ko: [
    '[1단원] 파이널 실전 모의고사',
    '11강 실전 모의고사 1회 국어 해설 58:20',
    '12강 실전 모의고사 1회 수학 해설 1:12:05',
    '13강 실전 모의고사 1회 영어 해설 45분',
    '[2단원] 수능 전날 총정리',
    '14강 시험장에 들고 갈 공식 정리 32:40',
    '15강 영어 듣기 실전 감각 25문항',
    '16강 국어 80분 시간 배분 전략 18분',
  ],
} as const;

/** The dialog of many lectures at once, with a syllabus pasted in it and read. */
export async function pasteSyllabus(root: HTMLElement, signal: AbortSignal): Promise<void> {
  await clickTrigger(root, byId('plan-bulk-add'), signal);
  const lines = SYLLABUS[storyLocale()].join('\n');
  await typeInto(document, byId('bulk-syllabus'), lines, signal);
  await waitForSelector(document, byId('bulk-item'), signal);
  const totals = await waitForSelector(document, byId('bulk-totals'), signal);
  reveal(totals);
}

/**
 * Two chapters and six lectures are listed as read, ready to be made with one press: a length in
 * whole minutes, the seconds rounded up, and questions counted as questions and not as time.
 */
export async function readsSyllabus({ canvasElement }: Played): Promise<void> {
  await waitForScreenReady(canvasElement);
  const dialog = await waitForTestId(document, 'bulk-lecture-dialog');
  await expect(dialog.querySelectorAll(byId('bulk-item')).length).toBe(
    SYLLABUS[storyLocale()].length,
  );
  const amounts = [...dialog.querySelectorAll('[data-kind="unit"]')].map((lecture) => [
    lecture.querySelector<HTMLInputElement>(byId('bulk-item-amount'))?.value,
    lecture.querySelector<HTMLSelectElement>(byId('bulk-item-unit'))?.value,
  ]);
  await expect(amounts).toEqual([
    ['59', 'minutes'],
    ['73', 'minutes'],
    ['45', 'minutes'],
    ['33', 'minutes'],
    ['25', 'problems'],
    ['18', 'minutes'],
  ]);
  await expect((await waitForTestId(dialog, 'bulk-totals')).textContent.trim()).toBe(
    bi(
      storyLocale(),
      'Chapters 2 · Lectures 6 · Total 3h 48m',
      '장 2개 · 강의 6개 · 총 시간 3시간 48분',
    ),
  );
  await expect(await waitForTestId(dialog, 'bulk-submit')).toBeEnabled();
}
